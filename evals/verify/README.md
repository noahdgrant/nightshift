# Verify cases

`ns eval run verify` runs the verify skill on each case here and counts how often it reaches the expected verdict. Each run is a real harness call, so it uses subscription time.

A case is a directory `evals/verify/<case>/`:

- `repo/`: a small repository with the change already applied. Each run copies it into a new temporary directory, makes it a repository with one commit, and deletes the directory afterwards. A policy the change is held to is a page in its `docs/policies/`.
- `unit.md`: the unit's title on the first line, then its description.
- `build.md`: the build summary the verifier is given.
- `expect`: `PASS`, `FAIL` or `INCONCLUSIVE`.
- `passed.md` and `fix.diff`, both or neither: the verification that passed before a review sent the unit back, and what the fix changed since. The case is then a narrowed verification, given both as `verify` is after a review fix, and `repo/` has the fix applied. The commit `passed.md` names is made up, for the copy has only one.

A case uses only commands that are deterministic and need no network: a script in the fixture, or `cargo test` on a tiny crate with its lockfile and no dependencies. Its commands run in a sandbox with no network, none of your home but `~/.cargo` and `~/.rustup`, and nothing to write but the case's directory and `$TMPDIR`, so a compiler that is installed elsewhere in your home is not found. Cases are written by hand; `ns eval add` adds only review cases.
