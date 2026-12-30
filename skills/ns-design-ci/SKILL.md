---
name: ns-design-ci
description: "How a repository's CI pipeline is built: fast and parallel, every version pinned, one script for local and CI, and the checks every change request gets. Use when a unit adds or changes a workflow, a CI check or a script a workflow calls."
---

# CI design

Reference only. CI is the last guardrail before the main branch, so it is fast, repeatable and hard to get around. GitHub Actions is the first forge and the examples are its; on another forge the rules hold in its syntax.

## Every repository has

These checks, each with a name that never changes and each required by the branch protection: a check that is not required is only advice. A review by a model replaces none of them.

- **Code checks**: format, lint and tests, all of them, by the script that `.nightshift/check` runs.
- **Title check**: a commit's title is a Conventional Commit and the change request has the same title. One of them becomes the commit on main, by the forge's settings, and release tooling reads it.
- **Closes check**: the commit's body has the line `Closes #<unit>`, naming a unit that exists. It is the commit's body that reaches main where changes squash-merge with the commit's own message. **One commit check**: the change request holds exactly one commit, which a merge of main into it breaks. Only a release's own change requests are exempt from these three, known by a branch of this repository and never by a label or a fork's branch.
- **Secret scan**: no commit of the change holds a secret, in a file or its message, by a pinned standard scanner (Betterleaks, Gitleaks). It reads the history, since a secret a later commit removes is still published. It redacts what it finds and never sends it to a provider to test. The hook on commit scans the staged change too: a secret caught in CI has already left the machine and has to be revoked.
- **Dependency scan**: no lockfile holds a dependency with a known vulnerability, by a pinned standard scanner (OSV-Scanner for any language, or the language's own, such as `cargo deny`). It also runs every day on main, because an advisory arrives without a commit, and a failed run reaches a person. On a change request it runs only when a lockfile, its accepted findings or the scan changed, so a new advisory does not stop an unrelated change.

## Fast

- **Parallel**: once one job takes more than a few minutes, each independent check is its own job, with no `needs` on another check. Use `needs` only where a job consumes another's output, such as the list of changed parts below, or a release build that attaches a binary. Checks that share an expensive build (lint and tests on one compile) stay together or share a cache: measure before splitting.
- **Only what the change needs**: skipping is optional, and with no list of paths every part runs. Keep a list short, such as documents against everything else: one that maps each file to its checks grows until nobody can keep it right. A first job works out what changed and outputs it. Each job that can be skipped `needs` it and starts only when the change can affect it (a job-level `if`), so a job with nothing to do never takes a runner or pulls an image. Skip by what a check reads, not by extension: a markdown file the build embeds or a test reads still runs them. A changed file nobody listed runs everything.
- **Side by side, then sharded**: before splitting a slow suite across machines, run its independent cases side by side on one runner. Each case is isolated (its own ports, temporary directories and processes) and has its own log, printed when it fails, and a variable sets how many run at once, so a laptop can use fewer. Then shard by scenario with a matrix that reports through one required job.
- **Cached, never relied on**: a check passes the same with an empty cache. Only a push to main saves a cache, keyed on the hash of what defines it (lockfiles, toolchain files, the scripts that build it). Change requests only restore, so they start warm and cannot evict main's caches.
- **Cancelled only when superseded**: a code check on a change request cancels its older runs, and on main never. GitHub counts a cancelled run of a required check as a failure, so a stateless check that takes seconds (title, closes) is never cancelled, and does not trigger on `labeled`.
- **Timed**: every job sets `timeout-minutes`, a few times its normal length. A hung check costs more than a failed one.

## Pinned

A version moves only in a change request someone reviews, whether a person or an update bot opened it. Updating is a choice, never a side effect of a run.

- **Actions**: a full commit SHA with the version in a comment. A tag can be moved to other code, and `@main`, `@stable` and `@latest` are not versions.
- **Toolchains**: from one file in the repository that local and CI both read (`rust-toolchain.toml`, `.nvmrc`, `.tool-versions`), never `stable` or `latest` in the workflow. A pinned toolchain comes from its upstream release, checked against the published checksum and cached, not from a distribution's mirror.
- **Packages**: installed from the lockfile, failing when it is out of date (`cargo --locked`, `npm ci`, `uv sync --locked`).
- **Distribution packages**: a mirror can crawl without failing. One shared script installs them, with short network timeouts and retries, and the step that calls it has a `timeout-minutes` shorter than its job's.
- **Runners and images**: `ubuntu-24.04`, not `ubuntu-latest`; a container by digest.
- **Downloaded tools**: an exact version, checked against a checksum. Never `curl | sh` of the newest.

## One script

A check's logic is in a script the repository owns, which a person can run in a workspace; the workflow sets up and calls it, so no check is written twice. `.nightshift/check` holds the command that must pass before a change is done, and the hook on push runs it too. That is the whole script while it takes a few minutes, and CI then needs only one job, which runs the same. When it takes longer, it is a quick set of the parts, but only where CI runs every part the change can affect before a merge, and the branch protection requires that by name, since nothing else finds what the quick set leaves out. The hook on commit runs a `--fast` mode, which takes seconds, such as format and lint, and is never what `.nightshift/check` holds. A step only the workflow's YAML can run is behaviour nobody can test before pushing. In a hook, a scan whose scanner is not installed says what was not scanned and how to install it, and lets the commit through; anywhere else it fails.

- **Check parts are found, not listed.** Once the script has parts, each part (a language's lint, a platform's tests, an example's build) lives in a directory of its own holding its command, its description, its order, the CI job that runs it and whether it is in the quick set. The script and a CI matrix read those directories, so adding a part touches no file another unit adding one would, as `ns-design-architecture` says under "Features register themselves".
- **One interface to the parts**: `check` runs every part, `check --quick` the quick set, `check --job <job>` the parts of one CI job, so that parts which share a build share a job, and `check --list` prints each part with its description, so `AGENTS.md` points at it rather than describing every part. A job with no parts is an error, and so is a part whose job no workflow runs or the one required job does not `needs`. The jobs report through that required job, so a new part adds no required check to the branch protection.

## Safe

- **Least privilege**: `permissions: contents: read` at the top, and a job widens it only by what it needs.
- **Untrusted text**: a title, body, branch name or unit text goes in through `env:`, never as `${{ }}` inside a `run:` line.
- **Forks**: their code runs on `pull_request`, with no secrets. Never check out their code under `pull_request_target`.

## Reports

- **A required check always reports**: a workflow skipped by `paths:` or a branch filter never reports, so the merge waits forever. Skip inside it, with a job's `if`: a skipped job counts as passing. A step's `if` is only for a required check that must run and report on every change request, such as one on a release change request that changes only versions, and only when no expensive setup comes before the skip.
- **A skip never hides a failure**: a job is also skipped when a job it `needs` fails, and that counts as passing too. A job that needs the first job also runs when that one failed (`!cancelled()` with a test of its result). The one required job over a matrix needs every job it reports for, runs with `if: always()`, and fails if any of them failed or was cancelled.
- **A job's name is the contract**: protection requires it by name, and a rename quietly drops the requirement. The protection is a setting on the forge, not a file, so the change request says it must change.
- **Retry what can pass**: a check that reads the forge's state may retry a few times, as the closes check does for the forge's lag. A test is never rerun to turn it green: a flaky test gets its own unit.
- **Fail with the rule**: the message names what is wrong and where the rule is written.
- **Accepted findings**: each finding a scan is told to ignore is an entry with its reason in the scanner's own ignore file, committed, for one value or one advisory and never a whole rule, path or package. Turn off the comments in a source file that make a scanner skip a line (`betterleaks:allow`, `gitleaks:allow`): one accepts a finding with no reason, in a file no person has to merge. Accept a secret only when it is not one or is revoked, and an advisory only when it has no fix or cannot be reached, with a date after which the scan fails on it again. A person merges a change to these files.
