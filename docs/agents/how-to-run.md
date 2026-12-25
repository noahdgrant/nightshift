# How to run

How to run and verify the repository. Read by `ns-sdlc-verify`.

The checks are in `.nightshift/check`: it runs `scripts/ci-local.sh`, which runs `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` from `cli/`. `scripts/ci-local.sh --fast` skips the tests.

## Build and run the change

- Build: `cargo build --manifest-path cli/Cargo.toml`.
- Run what you built, not the installed `ns`: `NS_DEV=1 cli/target/debug/ns <command>`. `NS_DEV=1` skips the repository's pin, which would otherwise hand the command over to the pinned release.
- `ns` refuses most of its commands in a session it started, which `NS_SESSION` marks. To try one in a scratch repository with the fakes, start the built `ns` with `NS_SESSION=` in front. Never do that in this repository or a clone of it.
- `ns unit approve`, `ns unit run`, `ns runner start`, `ns runner install`, `ns session start`, `ns session end`, `ns pin set` and `ns self install` are refused to such a session everywhere, a scratch repository included, because they can lead to a merge or to a less strict review. So are the old `ns run`, `ns auto` and `ns upgrade`. Do not look for a way round. Prove a change to one of them with the tests, and name them. In `cli/tests/cli/`: `run.rs` and `hold.rs` (approve), `auto.rs` and `night.rs` (start), `session.rs`, `upgrade.rs` (pin) and `versions.rs` (install of a version, and the old spellings). `ns runner install` has unit tests, in `cli/src/commands/runner.rs`.
- Run a command the way a user would. For a change to `ns init`, `ns check`, `ns doctor` or `ns forge set`, make a scratch git repository in a temporary directory and run the command there.
- When the built `ns` runs in a scratch repository with a fake `gh` on `PATH`, set `GH_TOKEN` to any value, for example `GH_TOKEN=x`. Without it `ns` asks `gh auth token --user <account>` for the account named in the user's config, and a fake `gh` cannot answer. The value is never sent anywhere because `gh` is the fake. Do not use a real token there.
- To build in a temporary copy of the workspace, set `CARGO_TARGET_DIR` to a directory inside the copy (for example `$T/target`), never to `cli/target` in the workspace. Output built from the copy's path stays in the workspace's `target` and breaks its next build once the copy is deleted.

## What the tests do

The integration tests in `cli/tests/cli/` run the real `ns` binary with a fake `gh` that logs its calls, so they show what `ns` asks the forge to do. They do not show what GitHub does.

## Do not

- Do not run `ns unit run`, `ns runner start`, `ns init`, `ns pin set` or `ns unit triage` against this repository's own forge to see a change working. They change real issues, labels and change requests. Use a scratch repository and the fakes, or the tests for those that are refused everywhere (above).
- Do not run a workflow here. Behavior that only GitHub shows (a workflow reacting to a label or a branch protection rule, for example) cannot be proved from a workspace. Say it is unproven, and what would prove it, rather than guessing.
