//! `bin/mtg-cube-check-launch`, run against a fake release in a `file://` directory.
//!
//! These tests spawn `sh`: the launcher is POSIX sh because it runs before the Rust binary
//! exists, so running it is the only way to test it. It in turn calls `curl` and a sha256 tool;
//! `uname` is stubbed so the release target is the same on every host.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LAUNCHER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../bin/mtg-cube-check-launch"
);
const TARGET: &str = "x86_64-unknown-linux-gnu";
const MAC_TARGET: &str = "aarch64-apple-darwin";
const CACHED: &str = "mtg-cube-check-9.9.9-x86_64-unknown-linux-gnu";

/// A command that inherits only `PATH`, so the caller's proxy, `HOME` or cache variables cannot
/// change what a test does.
fn clean_sh() -> Command {
    let mut cmd = Command::new("sh");
    cmd.env_clear().env("PATH", std::env::var("PATH").unwrap());
    cmd
}

/// A scratch directory holding a release, a cache, a `uname` stub and a launcher copy.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sh(script: &str, args: &[&Path]) -> String {
    let out = clean_sh()
        .args(["-c", script, "sh"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{script}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Written by a child process: a write handle held here could be inherited by another test's
/// spawn, and executing the file would then fail as busy.
fn executable(path: &Path, body: &str) {
    sh(
        &format!("cat > \"$1\" <<'STUB'\n#!/bin/sh\n{body}\nSTUB\nchmod 755 \"$1\""),
        &[path],
    );
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("rel/v9.9.9")).unwrap();
        fs::create_dir_all(dir.join("stub")).unwrap();
        let f = Fixture(dir);
        for target in [TARGET, MAC_TARGET] {
            executable(&f.release(target), "echo \"fake-check $*\"");
        }
        f.platform("Linux", "x86_64");
        f
    }

    fn release(&self, target: &str) -> PathBuf {
        self.0.join(format!("rel/v9.9.9/mtg-cube-check-{target}"))
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache")
    }

    fn platform(&self, system: &str, machine: &str) {
        executable(
            &self.0.join("stub/uname"),
            &format!("case \"$1\" in -s) echo {system} ;; -m) echo {machine} ;; esac"),
        );
    }

    fn good_pin(&self) -> String {
        self.good_pin_for(TARGET)
    }

    fn good_pin_for(&self, target: &str) -> String {
        let out = sh(
            "if command -v sha256sum >/dev/null 2>&1; then sha256sum \"$1\"; else shasum -a 256 \"$1\"; fi",
            &[&self.release(target)],
        );
        out.split_whitespace().next().unwrap().to_string()
    }

    /// A launcher copy pinned to release 9.9.9 with `pin` for the stubbed target.
    fn pinned(&self, pin: &str) -> PathBuf {
        self.pinned_for(TARGET, pin)
    }

    fn pinned_for(&self, target: &str, pin: &str) -> PathBuf {
        let var = format!("SHA256_{}=", target.replace('-', "_"));
        let mut rewritten = 0;
        let text: String = fs::read_to_string(LAUNCHER)
            .unwrap()
            .lines()
            .map(|line| {
                if line.starts_with("VERSION=") {
                    rewritten += 1;
                    "VERSION=\"9.9.9\"\n".to_string()
                } else if line.starts_with(&var) {
                    rewritten += 1;
                    format!("{var}\"{pin}\"\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        assert_eq!(rewritten, 2, "the launcher's pinned lines were not found");
        let path = self.0.join("launcher");
        fs::write(&path, text).unwrap();
        path
    }

    /// `launcher mcp` with the `uname` stub in front of `PATH` and nothing else set.
    fn command(&self, launcher: &Path) -> Command {
        let path = std::env::var("PATH").unwrap();
        let mut cmd = clean_sh();
        cmd.arg(launcher)
            .arg("mcp")
            .env("PATH", format!("{}:{path}", self.0.join("stub").display()));
        cmd
    }

    fn release_base(&self) -> String {
        format!("file://{}", self.0.join("rel").display())
    }

    fn run(&self, launcher: &Path) -> Output {
        self.command(launcher)
            .env("CLAUDE_PLUGIN_DATA", self.cache())
            .env("MTG_CUBE_CHECK_RELEASE_BASE", self.release_base())
            .output()
            .unwrap()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The launcher refused, naming `why`, and wrote nothing to stdout (the MCP channel).
fn assert_refused(out: &Output, why: &str) {
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(text(&out.stdout), "", "{out:?}");
    assert!(text(&out.stderr).contains(why), "{out:?}");
}

#[test]
fn a_verified_download_is_cached_and_run_with_its_arguments() {
    let f = Fixture::new("download");
    let out = f.run(&f.pinned(&f.good_pin()));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(text(&out.stdout), "fake-check mcp\n");
    assert!(text(&out.stderr).contains("downloading"), "{out:?}");
    assert!(f.cache().join(CACHED).is_file());
}

#[test]
fn a_cached_binary_is_run_without_a_download() {
    let f = Fixture::new("cached");
    let launcher = f.pinned(&f.good_pin());
    assert!(f.run(&launcher).status.success());
    fs::remove_file(f.release(TARGET)).unwrap();
    let out = f.run(&launcher);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(text(&out.stdout), "fake-check mcp\n");
}

#[test]
fn a_tampered_cached_binary_is_refused() {
    let f = Fixture::new("tampered");
    let launcher = f.pinned(&f.good_pin());
    assert!(f.run(&launcher).status.success());
    let bin = f.cache().join(CACHED);
    let mut body = fs::read(&bin).unwrap();
    body.extend_from_slice(b"echo tampered\n");
    fs::write(&bin, body).unwrap();
    assert_refused(&f.run(&launcher), "checksum mismatch for cached");
}

#[test]
fn a_download_that_misses_its_pin_is_refused_and_not_cached() {
    let f = Fixture::new("mismatch");
    let out = f.run(&f.pinned(&"0".repeat(64)));
    assert_refused(&out, "checksum mismatch");
    let kept: Vec<_> = fs::read_dir(f.cache())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("mtg-cube-check-"))
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn an_unsupported_platform_is_refused_by_name() {
    let f = Fixture::new("platform");
    let launcher = f.pinned(&f.good_pin());
    f.platform("Linux", "riscv64");
    assert_refused(&f.run(&launcher), "unsupported platform Linux/riscv64");
}

#[test]
fn a_launcher_with_no_pin_for_its_target_refuses() {
    let f = Fixture::new("unpinned");
    assert_refused(
        &f.run(&f.pinned("unpinned")),
        "no release of mtg-cube-check is pinned",
    );
}

#[test]
fn apple_silicon_runs_the_darwin_asset_against_the_darwin_pin() {
    let f = Fixture::new("darwin");
    let launcher = f.pinned_for(MAC_TARGET, &f.good_pin_for(MAC_TARGET));
    f.platform("Darwin", "arm64");
    let out = f.run(&launcher);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(text(&out.stdout), "fake-check mcp\n");
    let cached = format!("mtg-cube-check-9.9.9-{MAC_TARGET}");
    assert!(f.cache().join(cached).is_file());
}

#[test]
fn without_plugin_data_the_cache_is_under_xdg_then_home() {
    let f = Fixture::new("fallback");
    let launcher = f.pinned(&f.good_pin());
    let home = f.0.join("home");
    let xdg = f.0.join("xdg");
    for (xdg_set, dir) in [
        (true, xdg.join("mtg-cube-check")),
        (false, home.join(".cache/mtg-cube-check")),
    ] {
        let mut cmd = f.command(&launcher);
        cmd.env("MTG_CUBE_CHECK_RELEASE_BASE", f.release_base())
            .env("HOME", &home);
        if xdg_set {
            cmd.env("XDG_CACHE_HOME", &xdg);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(dir.join(CACHED).is_file(), "nothing cached in {dir:?}");
    }
}

#[test]
fn the_default_release_base_is_the_github_releases_of_this_repo() {
    let f = Fixture::new("default-base");
    // A `curl` that fails, so the URL is reported and no network is used.
    executable(&f.0.join("stub/curl"), "exit 22");
    let out = f
        .command(&f.pinned(&f.good_pin()))
        .env("CLAUDE_PLUGIN_DATA", f.cache())
        .output()
        .unwrap();
    assert_refused(
        &out,
        &format!(
            "cannot download https://github.com/DeckDumpster/mtg-cube/releases/download/v9.9.9/mtg-cube-check-{TARGET}"
        ),
    );
}

/// A launcher copy pinned to release 9.9.9 with `checker` for mtg-cube-check and `set_cube` for
/// mtg-set-cube, both on the stubbed Linux target.
fn pinned_both(f: &Fixture, checker: &str, set_cube: &str) -> PathBuf {
    let path = f.pinned(checker);
    let var = format!("SET_CUBE_SHA256_{}=", TARGET.replace('-', "_"));
    let text: String = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| {
            if line.starts_with(&var) {
                format!("{var}\"{set_cube}\"\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    assert!(
        text.contains(&format!("{var}\"{set_cube}\"")),
        "no {var} line"
    );
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn set_cube_runs_its_own_asset_against_its_own_pin() {
    let f = Fixture::new("set-cube");
    let asset = f.0.join(format!("rel/v9.9.9/mtg-set-cube-{TARGET}"));
    executable(&asset, "echo \"fake-set-cube $*\"");
    let sum = sh(
        "if command -v sha256sum >/dev/null 2>&1; then sha256sum \"$1\"; else shasum -a 256 \"$1\"; fi",
        &[&asset],
    );
    let sum = sum.split_whitespace().next().unwrap().to_string();
    let launcher = pinned_both(&f, &f.good_pin(), &sum);

    let path = std::env::var("PATH").unwrap();
    let out = clean_sh()
        .arg(&launcher)
        .args(["--set-cube", "plan", "isd"])
        .env("PATH", format!("{}:{path}", f.0.join("stub").display()))
        .env("CLAUDE_PLUGIN_DATA", f.cache())
        .env("MTG_CUBE_CHECK_RELEASE_BASE", f.release_base())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(text(&out.stdout), "fake-set-cube plan isd\n");
    assert!(
        f.cache()
            .join(format!("mtg-set-cube-9.9.9-{TARGET}"))
            .is_file()
    );

    // The checker's pin does not admit the set cube's asset.
    let crossed = pinned_both(&f, &f.good_pin(), &f.good_pin());
    let _ = fs::remove_file(f.cache().join(format!("mtg-set-cube-9.9.9-{TARGET}")));
    let out = clean_sh()
        .arg(&crossed)
        .arg("--set-cube")
        .env("PATH", format!("{}:{path}", f.0.join("stub").display()))
        .env("CLAUDE_PLUGIN_DATA", f.cache())
        .env("MTG_CUBE_CHECK_RELEASE_BASE", f.release_base())
        .output()
        .unwrap();
    assert_refused(&out, "checksum mismatch");
}

#[test]
fn set_cube_refuses_while_no_release_of_it_is_pinned() {
    let f = Fixture::new("set-cube-unpinned");
    let launcher = pinned_both(&f, &f.good_pin(), "unpinned");
    let path = std::env::var("PATH").unwrap();
    let out = clean_sh()
        .arg(&launcher)
        .arg("--set-cube")
        .env("PATH", format!("{}:{path}", f.0.join("stub").display()))
        .env("CLAUDE_PLUGIN_DATA", f.cache())
        .env("MTG_CUBE_CHECK_RELEASE_BASE", f.release_base())
        .output()
        .unwrap();
    assert_refused(&out, "no release of mtg-set-cube is pinned");
}
