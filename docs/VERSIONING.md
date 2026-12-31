# Versions and skills

For a person who keeps a repository on `ns`: which `ns` runs there, where its skills come from, and what an upgrade changes.

## The repository decides the version

`.nightshift/nightshift.toml` pins one version of `ns`. Whichever `ns` you start in the repository hands over to that one, so repositories on one machine can use different versions. `ns --version` prints the version that runs where you stand. `ns init`, `ns pin set`, `ns self install`, `ns forge set` and `ns doctor` do not hand over, so that they can repair a pin that does not work.

`ns pin set` pins the version of the `ns` you started and, for that version, writes its skills and hooks, adds the settings the file lacks, and says which defaults changed and what `ns doctor` now fails. Commit what it changed. `ns pin set <version>` names another version, and then you run `ns repository sync` for its skills and hooks.

A repository with a language pack also hears which lints the pack has that its settings lack, and how to add them. `ns` takes a `Cargo.toml` to hold the Rust pack when it names most of the pack's lints and sets `overflow-checks` below `[profile.release]`, and looks at no crate that `cargo vendor` wrote. `ns pin set` adds none, for a lint turned on could fail the checks of code nobody changed. The list is that of the `ns` you started, so when you name another version, start `ns pin set` with that one to see its list.

Each machine that has not got the pinned version says so and stops: `ns self install <version>` installs it.

A repository pinned to a version before 0.12.0 has the old spelling of the commands, such as `ns run`. A new spelling stops there and changes nothing, until `ns pin set` moves the pin.

## The skills come with the version

The skills are inside the binary, so the pin decides them too. They are not committed.

- **A session `ns` starts** has its skill's text in its prompt.
- **A session you start** finds them in `.claude/skills/ns-*`. `ns repository sync` writes them there, and a hook in `.claude/settings.json` runs it whenever a session starts.
- **`ns-setup`** is needed before a repository has any, so `ns self install` puts it with your own skills, in `~/.claude/skills`. It is that of the `ns` you ran, whatever version you named.

A repository gets only the skills it can use: `ns-supervise` with the factory, `ns-sdlc-release` with a deploy page, `ns-sdlc-maintain` with a signal in `[signals]`.

Do not edit a copy, for the next sync replaces it. Change what a skill does here through what it reads: `REVIEW.md`, `docs/agents/` and the coding standards.

## Working on nightshift itself

This repository pins the last release, and the release workflow moves the pin. Set `NS_DEV=1` to run your own build: it skips the pin, `ns repository sync` links `.claude/skills/ns-*` to `skills/`, so an edit shows without a build, and the sessions `ns` starts call that same build.
