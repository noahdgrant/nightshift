# Nightshift

- **Language**: `docs/GLOSSARY.md`. Use its words in code, docs and skills, and never a word it lists under _Avoid_.
- **Coding standards**: `docs/CODING_STANDARDS.md`.
- **Checks**: `.nightshift/check` holds the command that runs the repository's checks, `scripts/ci-local.sh`: the cargo fmt, clippy and test checks CI runs. They pass before a change is done; `--fast` skips the tests. Enable the hooks once per clone with `git config core.hooksPath .githooks`: pre-commit runs `--fast`, pre-push runs everything. Never bypass them.
- **Scans**: `scripts/scan-secrets.sh` and `scripts/scan-dependencies.sh`, which the hooks and CI run. Install their pinned scanners once per machine with `scripts/scanner.sh install`; without them the hooks warn and scan nothing. Accept a finding, with its reason, in `.betterleaksignore` or `cli/osv-scanner.toml`.
- **Cargo**: the crate is in `cli/`, and the repository root has no `Cargo.toml`. Run `cargo` from `cli/`, or use `scripts/ci-local.sh`, which does.
- **A new model**: `docs/MODEL_CHANGE.md` says how the skills and prompts are cut when the model changes.
- **Titles**: the title of a commit is a Conventional Commit, `type(scope): subject`, and its change request has the same title.
- **Issues**: each change closes an issue, with the line `Closes #<number>` in its commit's body and at the end of its change request's. With no issue for the work, open one first. Only a release closes none.
- **One commit**: a change request holds exactly one commit. Amend it for a later change, and rebase onto the base branch instead of merging it in.
- **Descriptions**: a change request has every section of `.github/pull_request_template.md`, filled in. Only a release has none.
- **Checks of these four**: `.github/scripts/check-conventions.sh`, which a workflow runs for each.
- **Releases**: release-please reads the titles to cut `vX.Y.Z` releases, and its change request and the pin update after it close no issue. `docs/agents/deploy.md` says who authorizes a release, how it is checked and what can be undone, and the skill `ns-sdlc-release` makes one by it.
- **Framework and factory**: the factory runs the framework. Any difference needs a reason that only the factory has.
- **Project pages**: `docs/agents/` says what the repository is built with and how to run it.
- **Stages**: a change goes from intent to spec, plan, build, review and ship. Each stage has a skill, `ns-sdlc-<stage>`, and a small change can start at build. Load `ns-sdlc-ship` before you open or merge a change request (a pull request).
