# Stack

What the repository is built with. Read by `ns-triage` and `ns-sdlc-plan`.

- **Language**: Rust, edition 2021, on the toolchain `rust-toolchain.toml` pins (1.95.0, with `clippy` and `rustfmt`).
- **Crate**: one crate, `nightshift`, in `cli/`. It builds the `ns` binary (`cli/src/main.rs`). Dependencies are few: `clap` for the command line, `anyhow` for errors, `serde_json` for the JSON `ns` prints, `toml_edit` for `nightshift.toml`, `globset`, `sha2` and `chrono`.
- **Tools behind a seam**: the harness (Claude Code), the forge (GitHub, through the `gh` CLI), the VCS (git) and the OS (Linux) are traits with one implementation each. Code outside a seam does not name the tool. `docs/GLOSSARY.md` has the words to use.
- **Skills**: `skills/ns-*/SKILL.md`. They hold in any session; `cli/prompts/<skill>.md` holds what `ns` adds for a unit, such as the format of the reply it reads. `cli/prompts/risk.md` has no skill: it is all the risk classifier is told. Both are embedded in the binary, so a release pins them.
- **Evals**: `evals/review` holds the cases `ns eval run review` runs against the review skill and `evals/verify` those of the verify skill. `evals/intent`, `evals/spec` and `evals/plan` hold conversations with a scripted person for those skills. `--against <commit>` compares the skill with an earlier version. A review case names its defect, so a `FAIL` for another reason is no catch. Each run is one or more real harness calls.
- **Docs**: `docs/` (glossary, coding standards, the state machine in `STATES.md`, versioning). `standards/CODING_STANDARDS.md` is the first version of `docs/CODING_STANDARDS.md` that `ns init` writes in a repository.
- **Release**: release-please reads Conventional Commit titles and opens the release change request; a Linux binary is attached to each GitHub release.
- **Where to look first**: a state is in `cli/src/states/`, a command in `cli/src/commands/`, the forge calls in `cli/src/forge/`.
