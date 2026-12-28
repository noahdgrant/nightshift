# Stack

What the repository is built with. Read by `ns-triage` and `ns-sdlc-plan`.

- **Language**: Rust, on the toolchain `rust-toolchain.toml` pins. One crate, in `cli/`, builds the `ns` binary. Dependencies are few, and `cli/Cargo.toml` lists them.
- **Tools behind a seam**: the harness (Claude Code), the forge (GitHub, through the `gh` CLI), the VCS (git) and the OS (Linux) are traits with one implementation each. Code outside a seam does not name the tool.
- **Skills**: `skills/ns-*/SKILL.md`. They hold in any session; `cli/prompts/<skill>.md` holds what `ns` adds for a unit, such as the format of the reply it reads. `cli/prompts/risk.md` has no skill: it is all the risk classifier is told. Both are embedded in the binary, so a release pins them.
- **Evals**: `evals/` holds the cases `ns eval run <skill>` measures the skills `review`, `intent`, `spec` and `plan` on. Each run is real harness calls.
- **Standards**: `standards/CODING_STANDARDS.md` is what `ns init` writes into another repository. `docs/CODING_STANDARDS.md` is this repository's own.
- **Release**: release-please reads Conventional Commit titles and opens the release change request; a Linux binary is attached to each GitHub release.
- **Where to look first**: a state is in `cli/src/states/`, a command in `cli/src/commands/`, the forge calls in `cli/src/forge/`.
