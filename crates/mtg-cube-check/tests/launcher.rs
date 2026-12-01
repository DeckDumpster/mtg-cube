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
const CACHED: &str = "mtg-cube-check-9.9.9-x86_64-unknown-linux-gnu";

/// A scratch directory holding a release, a cache, a `uname` stub and a launcher copy.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sh(script: &str, args: &[&Path]) -> String {
    let out = Command::new("sh")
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
        executable(&f.release(), "echo \"fake-check $*\"");
        f.platform("Linux", "x86_64");
        f
    }

    fn release(&self) -> PathBuf {
        self.0.join(format!("rel/v9.9.9/mtg-cube-check-{TARGET}"))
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
        let out = sh(
            "if command -v sha256sum >/dev/null 2>&1; then sha256sum \"$1\"; else shasum -a 256 \"$1\"; fi",
            &[&self.release()],
        );
        out.split_whitespace().next().unwrap().to_string()
    }

    /// A launcher copy pinned to release 9.9.9 with `pin` for the stubbed target.
    fn pinned(&self, pin: &str) -> PathBuf {
        let var = format!("SHA256_{}=", TARGET.replace('-', "_"));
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

    fn run(&self, launcher: &Path) -> Output {
        let path = std::env::var("PATH").unwrap();
        Command::new("sh")
            .arg(launcher)
            .arg("mcp")
            .env("PATH", format!("{}:{path}", self.0.join("stub").display()))
            .env("CLAUDE_PLUGIN_DATA", self.cache())
            .env(
                "MTG_CUBE_CHECK_RELEASE_BASE",
                format!("file://{}", self.0.join("rel").display()),
            )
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
    fs::remove_file(f.release()).unwrap();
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
fn the_launcher_as_shipped_refuses_because_nothing_is_pinned() {
    let f = Fixture::new("unpinned");
    assert_refused(&f.run(Path::new(LAUNCHER)), "no release is pinned");
}
