feat(cli): tally explains where its step comes from

Tell agents working in the repository where `tally` keeps its step, so they read it from the right place instead of guessing. Add a pointer to `AGENTS.md`. The repository's `.gitignore` already has `.tally/state.md`, which `tally sync` writes.
