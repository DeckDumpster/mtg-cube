# mtg-cube
Magic: The Gathering jumpstart-cube skill and checker for deckdumpster, as a Claude Code plugin

## Releasing

1. Tag `v<version>` and push the tag; `release.yml` publishes both binaries and a `SHA256SUMS`.
   (Dispatching `release.yml` by hand is a dry run unless you clear `dry_run`.)
2. When the release is up, run `cargo run -p xtask -- pin-release <version>` to pin it in the
   launcher, then bump the version in `.claude-plugin/plugin.json` and `Cargo.toml` and refresh
   `Cargo.lock` (`cargo update --workspace`): `release.yml` builds with `--locked`.
3. Land that through the queue.
