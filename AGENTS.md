# Nightshift

- **Language**: `docs/GLOSSARY.md`. Use its words in code, docs and skills, and never a word it lists under _Avoid_.
- **Coding standards**: `.nightshift/coding-standards.md` (any language), then `docs/CODING_STANDARDS.md` (Rust and nightshift).
- **Checks**: `scripts/ci-local.sh` runs the cargo fmt, clippy and test checks CI runs (CI also runs the marker check through `ns check`); `--fast` skips the tests. Enable the hooks once per clone with `git config core.hooksPath .githooks`: pre-commit runs `--fast`, pre-push runs everything. Never bypass them.
- **Scans**: `scripts/scan-secrets.sh` and `scripts/scan-dependencies.sh`, which the hooks and CI run. Install their pinned scanners once per machine with `scripts/scanner.sh install`; without them the hooks warn and scan nothing. Accept a finding, with its reason, in `.betterleaksignore` or `cli/osv-scanner.toml`.
- **Cargo**: the crate is in `cli/`, and the repository root has no `Cargo.toml`. Run `cargo` from `cli/`, or use `scripts/ci-local.sh`, which does.
- **Commits and PRs**: titles are Conventional Commits (`type(scope): subject`); release-please reads them to cut `vX.Y.Z` releases.
