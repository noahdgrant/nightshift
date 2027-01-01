<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img alt="nightshift" src="docs/assets/logo-light.svg" width="360">
  </picture>
</h1>

Nightshift is an opinionated software factory for people who build with [Claude Code](https://code.claude.com/docs). Its command, `ns`, gives a repository the rules, checks and skills that every session follows, and can then take GitHub issues to merged changes while you are away.

It has two layers:

- **The framework** is what any session in the repository follows: one command that runs the checks, the coding standards, short pages about the project, and a skill for each stage of a change. You go on working in Claude Code as you do now.
- **The factory** goes on top, where you want it. `ns` takes a unit, which is a GitHub issue, and builds it, reviews it and opens a change request (a pull request) for it. It starts the sessions itself.

## The stages of a change

```mermaid
flowchart LR
    intent --> spec --> plan --> build --> review --> ship --> release --> maintain
    review -. findings .-> build
    maintain -. a new problem .-> intent
```

| Stage | What it is for |
| --- | --- |
| intent | Say what is wanted and why, in your own words. |
| spec | Settle what must be true when it is done, for you to approve. |
| plan | Cut the work into small slices, each proven on its own. |
| build | Write it test-first, until the checks pass. |
| review | Prove that it does what was asked, and find what is wrong with it. |
| ship | Open the change request, see its checks and comments through, and merge it. |
| release | Publish or deploy it, in a project with a `docs/agents/deploy.md`. |
| maintain | Look into a problem in what is running, in a project that names a signal to watch. |

In a session, ask for what you want, such as "plan issue 12" or "review this branch", or type the stage's skill, such as `/ns-sdlc-plan`. "What is the next step for issue 12?" gets the step, the reason and what it needs from you. A small change can start at build. A project gets the skills of release and maintain only when it has the page or the signal.

## Install

You need git 2.40 or newer, [Claude Code](https://code.claude.com/docs/en/setup) with a login, and the [GitHub CLI](https://cli.github.com) with a login. On Linux (x86_64):

```bash
dir=$(mktemp -d)
gh release download --repo noahdgrant/nightshift --pattern '*.tar.gz' --dir "$dir"
tar -xzf "$dir"/ns-*.tar.gz -C "$dir"
install -D -m 755 "$dir"/ns-*/ns ~/.local/bin/ns
ns self install
```

`~/.local/bin` has to be on your `PATH`. The last command puts the skill `ns-setup` with your own Claude Code skills. To build `ns` from a checkout instead, run `cargo install --path cli`, then `ns self install`.

Each repository is pinned to one version of `ns`. To move it to a newer one, install that one as above, then run `ns pin set` in the repository and commit what it changes.

## Set up a repository

Start a Claude Code session in the repository and type `/ns-setup`. It studies the project, asks what it cannot find out, writes the pages with you, and proves that the checks and a fresh session work.

To do it by hand:

1. Run `ns init` and answer its questions, or give the answers as flags, which `ns init --help` lists. It prints each file it wrote.
2. Fill in each line that starts with `Replace this with`, and the comments in `REVIEW.md`.
3. Run `ns doctor`, which says what is still missing and how to fix it.
4. Commit the result.

From then on, a session that changed files is told to run the checks before it finishes, and is refused a merge while a check on the change request is unfinished or failed. That catches mistakes and is no barrier, so have the branch rules on GitHub require the checks that must hold. `[check]` in `.nightshift/nightshift.toml` turns either off, and what you merge yourself is not held. That file holds every other setting too, each with a comment that says what it does.

## Run your first unit

The factory needs a repository on GitHub. Its sessions run on your machine, as you, and use your Claude subscription. Rules and a classifier refuse what they should not do, such as a push, but there is no sandbox. Where that is not enough, run `ns` in a container or a virtual machine that holds only the credentials it needs.

```bash
ns forge set github <account>   # the account that opens change requests, from `gh auth status`
ns init --factory               # adds the factory to the framework; commit and push what it writes
ns doctor
```

Pick a small issue that says what passes or fails, such as a missing test. With number 12:

```bash
ns unit triage 12   # decides what the unit needs next, and says so on the issue
ns unit run 12      # runs one state and stops, so you can look; run it again to go on
```

The last state opens the change request and leaves the merge to you. When you trust it, `ns unit run 12 --gates auto` goes on without stopping, and `--merge` also merges once the checks pass, except for a path that has an owner in `.github/CODEOWNERS` or a merge that `docs/agents/deploy.md` guards. `ns init --factory` gives one to the files that decide whether a change passes. Add the paths you want to merge yourself.

You approve each spec, and the plan of a risky change, before anything is built from it. `ns unit list --attention` lists what waits for you and what to do. `ns unit define 12` works out a spec with you when an issue is too vague.

To work through the units that are ready, unattended, run `ns runner start --until 06:30`. `ns runner install` does that every night.

## Where to look next

- **A command**: `ns --help`, and `--help` on each command below it.
- **What `ns` does with a unit, and why one is stuck or waits**: [docs/STATES.md](docs/STATES.md).
- **The JSON that commands print**: [docs/EVENTS.md](docs/EVENTS.md).
- **What a word means here**: [docs/GLOSSARY.md](docs/GLOSSARY.md).
- **How versions and skills reach a repository**: [docs/VERSIONING.md](docs/VERSIONING.md).
- **Working on nightshift itself**: [AGENTS.md](AGENTS.md).

## Credits

Adapted from [mattpocock/skills](https://github.com/mattpocock/skills), [cursor/plugins pstack](https://github.com/cursor/plugins/tree/main/pstack) and [addyosmani/agent-skills](https://github.com/addyosmani/agent-skills). See [NOTICE.md](NOTICE.md).
