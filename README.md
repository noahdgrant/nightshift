<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img alt="nightshift" src="docs/assets/logo-light.svg" width="360">
  </picture>
</h1>

An opinionated software factory for building robust and reliable applications. The factory takes a piece of work through the entire software development lifecycle (SDLC): triage, define, plan, build, verify, review, and ship.

## How it works

```
 outer loop                            inner loop (the factory)
 issue ─► ns-triage ─┬────────────────────────────────► ns-sdlc-build ─► ns-sdlc-verify ─► ns-sdlc-review ─► ship ─► PR
                     ├─ needs-define ─► ns-sdlc-spec ─► ns-sdlc-plan ─┘
                     └─ needs-repro ──► ns-troubleshoot ──────────────┘
```

## Install

`ns` needs git, 2.40 or newer. With an older one it cannot compare a rebased unit with the one its review passed, and has it verified and reviewed again.

From a release, on Linux (x86_64):

```bash
gh release download --repo noahdgrant/nightshift --pattern '*.tar.gz' --dir /tmp/ns
tar -xzf /tmp/ns/ns-*.tar.gz -C /tmp/ns
install -m 755 /tmp/ns/ns-*/ns ~/.local/bin/ns
```

From a checkout, to run what you are editing:

```bash
cargo install --path cli --force
```

Then put the skill that sets a repository up with your own skills, where Claude Code finds it in every project:

```bash
ns self install
```

It writes `~/.claude/skills/ns-setup/SKILL.md` (under `CLAUDE_CONFIG_DIR` when that is set). A skill of that name that `ns` did not write is left alone. Run it again after you update `ns`. The other skills are inside the binary too, and `ns init` puts them in the repository. A repository is pinned to one version of `ns`; see [`docs/VERSIONING.md`](docs/VERSIONING.md).

## Setup

`ns` has two layers. The **framework** is what any session in a repository follows, whether or not `ns` started it: the checks command, the coding standards, `AGENTS.md`, the project pages and the skills. It needs git and no forge. The **factory** takes a unit from the forge to a merged change, and is added on top only where you want it.

Log in to Claude with your Claude subscription (`claude /login`).

### The framework

In a Claude Code session in the project, ask it to set the repository up with `ns`, or type `/ns-setup`. The skill studies the repository, asks you what it cannot find out, runs `ns init`, drafts the pages and `CODEOWNERS` for you to correct, and proves the setup in a clone that it deletes after: the checks pass, a change broken on purpose fails them, the project starts from `docs/agents/how-to-run.md` alone, and a fresh session makes a small change by the repository's rules. That last session counts against your usage, so the skill asks first, as it does before a commit, a push or an issue.

To do it by hand, run `ns init` in the project, fill in the pages and commit what it leaves:

- `.nightshift/check`, the command `ns` runs as the repository's checks. `ns init` looks for it (`make check` when a `Makefile` has a `check` target, else the usual checks for `Cargo.toml`, a `package.json` with a `test` script, `go.mod` or `pyproject.toml`), proposes it, and asks you to accept or edit it; when it finds nothing it asks with no proposal. `--check '<command>'` gives the command and skips the question. With no terminal, no `--check` and nothing found, `ns init` fails rather than leave the repository with no checks. If the command is wrong, replace it with the one that runs format, lint and tests, such as `scripts/ci-local.sh`.
- `AGENTS.md`, the short rules every session follows, whether or not `ns` started it: the checks, the coding standards, the project pages, the stages, the conventions you choose (below) and, when the repository has a `CODEOWNERS`, that a change to a file with an owner waits for that owner's approval. When the repository has neither `AGENTS.md` nor `CLAUDE.md`, `ns` writes both, `CLAUDE.md` holding `@AGENTS.md`; an existing one keeps its text and is given the lines it lacks at its end. When both exist and `CLAUDE.md` does not lead to `AGENTS.md`, a Claude Code session would read only the first, so `ns init` adds the line `@AGENTS.md` to its end and says so.
- `docs/CODING_STANDARDS.md`, a first version of the coding standards. It is yours to change: `ns` never writes it again.
- Two short pages for a person to fill in: `docs/agents/stack.md` (read by `ns-sdlc-plan`, and by `ns-triage` with the factory) and `docs/agents/how-to-run.md` (read by `ns-sdlc-verify`).
- For a project that deploys or publishes anything, `docs/agents/deploy.md`: where it goes, who may authorize that, the command, how to tell that it is healthy, and how to go back or what is checked first when there is no way back. A session does not deploy without the authorization the page names. A command that nobody has run yet is marked `(not proven)`. A repository with this page also gets the skill `ns-sdlc-release`, which makes a release by it, and a hook that asks a person before a command the page guards (see "Commands a person must authorize").
- Only for a project with policies, its own rules on a subject such as privacy, one page each in `docs/policies/`. `ns init` neither asks nor writes one, for an empty page helps nobody: the `ns-setup` skill asks once and drafts them with you, or you write them. A page has a line `**Owner**: <who decides what it says>`, a line `**Stages**: spec, build, review` with the stages that work to it, and its rules. A rule that must always hold ends with `**Always**:` and the check or hook that enforces it, or that nothing does yet, since a page only advises.
- `REVIEW.md`, what a review must know about the repository: what the product is, where its risks are, what is costly to fix, what failure means there, what to skip and how many nits to allow. `ns-sdlc-review` and [Claude Code's `/code-review`](https://code.claude.com/docs/en/code-review) both read it, each as it is before the change under review. Fill in the first four, each in place of the comment that asks for it.
- `.claude/settings.json`, whose hooks keep the skills current in a Claude Code session and hold it and its merges to the checks (see "What holds a session to the checks" and "What holds a merge to the checks"). In a session, ask for what you want ("review this branch", "verify it", "merge it when it is green") or type the name of a skill. Typing `/ns-sdlc-` lists the stages a change goes through: intent, spec, plan, build, verify, review and ship, release in a project that has the deploy page, and maintain in one that names a signal (see "Watch what is running"). The skills work from the conversation and the diff, with no unit.
- `.nightshift/nightshift.toml`, which pins the repository to this version of `ns` and names the layer: `layer = "framework"`.
- With a remote on GitHub, a workflow in `.github/workflows/` for each convention you choose that the repository has no check of its own for (below), and `.github/scripts/check-conventions.sh`, which they call.
- With a remote on GitHub, two issue forms in `.github/ISSUE_TEMPLATE/`, one for a feature and one for a bug, which ask for the same sections as `ns-sdlc-intent`. They set only labels and types the repository has. A repository with an issue template of its own, in any place GitHub reads, gets none. Templates that an organization shares from its `.github` repository are not looked for, and GitHub stops showing those once the repository has its own.
- With a remote on GitHub or GitLab, a template for change requests with the sections Testing, Risk and How to revert: `.github/pull_request_template.md` or `.gitlab/merge_request_templates/Default.md`. `ns` takes a repository for one on GitLab when a remote's host has `gitlab` in its name, or when it has `.gitlab-ci.yml` or `.gitlab/`. A repository with a template of its own, in any place either forge reads, gets none. A template that an organization or a group shares, or that GitLab's settings hold, is not looked for: GitHub stops showing a shared one once the repository has its own. The change requests `ns` opens have the same sections, whatever the template says.

To go without the forms and the template, run `ns init --templates no`, the first time or later. It keeps `templates = false` in `[init]` of `.nightshift/nightshift.toml`, so no later `ns init` writes them, and it deletes none that are there. Without that answer, those you commit and then delete stay deleted in a full clone, and those you delete before you commit them are written again.

`ns init` asks how the repository works, and each answer has a flag, `yes` or `no`:

| Question | Flag |
| --- | --- |
| Are commit and change request titles Conventional Commits? | `--conventional-titles` |
| Does each change close an issue? | `--closes-issue` |
| Does a change request hold exactly one commit? | `--one-commit` |

The default is yes, except that in a repository with no remote a change does not have to close an issue. Each one you accept becomes a line of `AGENTS.md`, and the answers are kept in `[conventions]` of `.nightshift/nightshift.toml`. With no terminal, a question no flag answers takes its default, and the `conventions` of the printed JSON name the source of each answer, such as `default`. `--factory` turns all three on without asking, because the factory works by them. `ns` knows each line by its label, such as `- **Titles**`, so you can reword the rest. An answer turned to no later is saved, but its line in `AGENTS.md` is yours to remove, and `ns init` says so.

Each convention you choose is also checked on every change request, by a workflow that needs no `ns`:

| Workflow | Check | It passes when |
| --- | --- | --- |
| `pr-title.yml` | `Conventional Commit title` | the commit's title is a Conventional Commit and the change request has the same title |
| `closes-unit.yml` | `Closes a unit` | the commit's body has a line such as `Closes #12`, and that issue exists |
| `one-commit.yml` | `One commit` | the change request holds exactly one commit; a merge from the "Update branch" button is a second one |

When the repository has a check of its own for one of them, name its workflow and the name the check reports in `.nightshift/nightshift.toml`:

```toml
[conventions]
closes_issue = true
closes_issue_check = { workflow = ".github/workflows/closes-issue.yml", name = "Closes an issue" }
```

`conventional_titles_check` and `one_commit_check` do the same for the other two. `ns init` then writes no workflow for that convention, and `ns init` and `ns doctor` look at yours and have the branch rules require its name. To set it before the first `ns init`, make the file with these lines and `layer = "framework"` above them. Set later, delete the workflow `ns init` wrote, and take its check out of the branch rules when they require it. What your check passes is up to you; the rest of this section is about those `ns` writes.

- A **release's own changes**, from release-please or an update of the `ns` pin, are exempt. They are known by their branch in the repository itself, `release-please--…` or `ns-pin--v…`, so a fork cannot claim it.
- A **revert** is a change like any other: titled `revert: …`, and closing an issue.
- In a **merge queue** each check passes, and says that it was proven on the change request, which cannot enter the queue before a required check has passed on it.
- A **stacked** change request passes with the branch below it as its base. Once that one has merged, it holds both commits until you rebase it.

A check blocks a merge only when the branch rules require it. On a terminal `ns init` offers to have the forge do that, and `--require-checks yes` or `no` answers without asking; with neither, it leaves the forge alone. The question and what it says it did name the repository whose rules change: in a fork that also has the original as a remote, `gh` may take the original. With `--require-checks yes` nobody is asked, so `ns` then changes no rule unless `gh` means the repository `origin` points at (a renamed one still counts). It names both, and `gh repo set-default <owner>/<repo>` says which one you mean, or `GH_HOST=<host>` when they are on different hosts. It adds the checks to the ruleset or classic protection that already requires checks on the default branch and keeps every other setting there; when there is none, it makes a ruleset named `Required checks`. A ruleset it cannot read whole, or one that covers other branches or belongs to the organization, it leaves as it is and says what to add by hand. It requires a check only when it is sure that a job in your workflow reports it on every change request, and in the merge queue when the branch has one: a check that nobody reports would block every merge. For a job with another name, a matrix, a call of another workflow, or a `paths` or `branches` filter it says so instead. Changing the rules takes an administrator of the repository. From then on, a commit reaches the default branch only through a change request, unless a rule lets someone past.

The closing line has to reach the base branch with the commit. Under Settings, General, Pull Requests, allow only squash merging, with a default message that takes in the commit's own, such as "Default message" or "Pull request title and commit details". The workflows are yours: `ns` never writes over one that exists. `ns init` and `ns doctor` name one that does not call the script, such as a `closes-unit.yml` or `pr-title.yml` from an earlier `ns`, which never read the commit. To get this version's, delete yours and run `ns init`; to keep yours, name it in the settings as above. An old `closes-unit.yml` that has `labeled` in its types or a `concurrency` block with `cancel-in-progress` blocks merges, because GitHub counts each cancelled run as a failure.

GitHub is the only forge the workflows run on. With no remote there, `ns init` writes none, and it and `ns doctor` say that nothing enforces the conventions. `ns` tells by the address of each remote: a host of GitHub's own, one that `gh` has a login for or `GH_HOST` names (an Enterprise server), or an alias in your SSH settings for one of these. For a repository on a host of GitHub's own, on a machine without `gh` or without a login, `ns init` still writes the workflows and says what to set up; `ns doctor` says that it could not check the branch rules, which fails only a repository with the factory. An Enterprise server on a host of its own is known only by its login or `GH_HOST`, so log in there first (`gh auth login --hostname <host>`): until then `ns init` writes no workflow, and `ns doctor` passes and says that no remote is on GitHub.

It also asks, once, what the project is and what it is not (`--project-is`, `--project-is-not`). Both are optional. An answer becomes a line of `AGENTS.md`, which `ns-triage` reads before it turns a unit down or sends it to be defined.

It asks once, too, whether the project deploys or publishes anything (`--deploys yes` or `no`). Only a yes writes `docs/agents/deploy.md`, and a line of `AGENTS.md` that leads to it. With no terminal and no flag it writes neither, and says how to ask for them when there is no page. It does not mention a page that is there and that `AGENTS.md` does not name: `--deploys yes` adds the line for it.

And it asks once whether a session that changed files is told to run the checks before it finishes (`--check-before-finish yes` or `no`). The default is yes; the next section says what that does.

Run again, `ns init` writes only what is missing and leaves the files you edited as they are. The JSON it prints names each file it wrote or changed: `files_written`, which are yours to commit, and `skill_files_written`, the copies of the skills, which stay out of your changes. `skills_removed` names the copies it took away.

### What holds a session to the checks

`AGENTS.md` asks every session to run the checks, and a session can forget. So `ns init` and `ns repository sync` also install two hooks in `.claude/settings.json`: `ns hook run prompt` notes the time and what is not committed as a prompt comes in, and `ns hook run finish` looks as the session is about to finish. When files were written in the checkout since the prompt, committed or not, and `ns check` has not passed since they were, the session is told to run `ns check` first.

- **It is not held** for what was there before your prompt, committed since or not, nor for a pull, a fast-forward, a switch of branch, a commit that is empty or only has a new message, or a rebase that leaves every file as it was, such as a squash. Nor is it held for files that are, all together, as `ns check` last passed them, or for a linked worktree inside the checkout, such as `.claude/worktrees/x`. Work in a new repository inside it, as after `git init web`, does hold the session. After you interrupt a session, what it wrote by then no longer counts. While it waits for a subagent or for `ns check` in the background, it is held only once that has ended.
- **It never loops.** A session is held once after a prompt. It is held again, three times at most, only when it ran `ns check` and then changed files. When you told it to stop or not to run the checks, or when they cannot run or keep failing, it finishes and says so, and you see a line from `ns` that the checks have not passed.
- **What it gets wrong.** A file that you or another session writes in the checkout while the session works counts as the session's, so it is held once for it. So does one you write before the next prompt when the turn before ended without a finish, as when the terminal was closed. A rebase onto a branch that has moved holds the session, for that mix of files was never checked. It goes by `ns check`, so a run of the command itself does not count: have `AGENTS.md` name `ns check` and no script of your own.
- **What it misses.** Unchecked work the session commits and then moves away from, as by a switch back to `main`, or leaves in another checkout, holds nobody. Neither does a file written while the checks run and pass. Nor does a change that keeps the size of a file that was not committed before the prompt, when the files that were not committed come to more than 16 MB, an edit of a file inside a submodule, the commit of a submodule that was moved to another commit, or a commit in a repository whose reflog is turned off. The checks on the forge are for those.
- **What it costs.** The end of a session takes a moment, except after an edit made since the checks passed: then it reads every file that is not ignored, once, to see whether they are as they passed. In a checkout of 60,000 files (472 MB) that took 3 to 5 seconds.

The hooks do nothing on a machine without `ns`, with an `ns` that does not know them or without the pinned one, and in the sessions `ns` starts, whose checks `ns` runs itself. To turn them off, set this and run `ns repository sync`, which removes them:

```toml
[check]
before_finish = false
```

### What holds a merge to the checks

A forge merges once the checks it *requires* have passed, and lets an owner pass those too. So `ns hook run pre-tool` runs before each shell command of a session, and before a tool of an MCP server whose name says that it merges. A merge of a change request, such as `gh pr merge 34`, is looked up on the forge:

- **It is refused** while a check on it, required or not, is unfinished, failed or cancelled, and the session is told which. So is one right after a push, while a workflow of the new commit still runs or no check is there yet, one whose workflow ended without a check because it waits for a person's approval, was cancelled or could not start, and `--auto` while a check runs that the forge does not require. So is a merge that follows anything but a read in the same command, such as a push, `gh pr update-branch` or a script: it may change what is merged, so it runs on its own. A skipped check does not count, and a change request without any check merges five minutes after its last change, or at once in a repository without checks.
- **You are asked** when the forge gives no answer or the command does not say for certain what it merges. In the mode `bypassPermissions`, which may skip the question, it is refused.
- **Its first merge is refused once** when the session has not loaded the skill `ns-sdlc-ship`, in a repository that has that skill. Its transcript says whether it has; when that cannot be read, the merge is not held for it.

No permission mode turns this off, and an approval ahead of time does not either. What you merge yourself, and what `ns` merges, does not pass through it. What it does not see is in the list under "Commands a person must authorize". To turn it off, set this and run `ns repository sync`; a session can then merge what CI has not passed, unless the forge requires the check:

```toml
[check]
before_merge = false
```

### The factory

Tell `ns` which GitHub account opens the PRs and edits labels. The name is one of the accounts `gh auth status` lists:

```bash
ns forge set github <account>
```

It is kept in `~/.config/nightshift/config.toml`, not in the repository. A `GH_TOKEN` already set wins over it.

Then, in each project you want to run the factory on:

1. Run `ns init --factory`, in a new repository or in one that has the framework, which gets what is missing. Commit what it leaves beside the framework:
   - `docs/agents/labels.md`, a page for a person to fill in, read by `ns-triage` and `ns-sdlc-intent`.
   - The skills that are only about the factory, `ns-triage` and `ns-supervise`. Like the other skills they are not committed.
   - Hooks in `.claude/settings.json` that hold a session that supervises `ns` to the rules of `ns-supervise` (see below).
   - `.github/CODEOWNERS`, which says what a person must merge (see "Which changes wait for a person"), when the repository has no `CODEOWNERS`.
   - The factory's settings in `.nightshift/nightshift.toml`, and `layer = "factory"`.

   It also creates the labels `ns` uses on the forge, if they are missing, and sets the description of each one it owns when that differs from this version's (`ns doctor` fails on a label whose description differs, and says to run `ns init --factory`; labels outside its set are left alone): the `status:` labels it sets, the `type:` labels (the Conventional Commit types) and the `priority:` labels (`critical`, `high`, `medium`, `low`) that order the queue.
2. Create the `area:` labels for the parts of your project. `ns unit triage` only uses labels the repository has, and only you know the areas. Two units that share one do not run at once (see "Run several units at once"), so make them as fine as the work you want done in parallel.

A command that works on units, such as `ns unit run`, stops when the main checkout does not have the factory and says how to add it. A `.nightshift/nightshift.toml` that names no `layer` is from an `ns` before the layers: its repository keeps working as one with the factory, `ns doctor` fails its `layer` check until the file says which it is, and `ns init` without `--factory` stops rather than guess.

A unit's type is set by the repository's kind. Where the owner is an organization with native issue types, `ns unit triage` sets Feature for `feat` and Bug for `fix` and adds no `type:` label for them (`ns init --factory` does not create `type:feat` or `type:fix` there); every other type is set as Task and also keeps its `type:` label, which records the exact type. `ns init --factory` never creates or changes a native type, since that is an organization setting. If the organization has renamed or removed Feature, Bug or Task, or the repository is a personal one with no native types, the `type:` labels carry the type, as before.

Run `ns doctor` to confirm the setup. It prints a JSON object with one check each for the pin, the `layer`, the harness, `.nightshift/check`, the `instructions` (a session you start must read `AGENTS.md`, and it must hold a line for each convention chosen), the coding standards (`docs/CODING_STANDARDS.md` must exist, and `.nightshift/coding-standards.md`, which an earlier `ns` kept, must be gone; `ns` never deletes it), the `review` page (not left at its old path, `docs/agents/review.md`, nor named in another case), the `pages` (none that `ns init` wrote, the deploy page included, still holds, word for word, a line that asks to be replaced: those that start `Replace this with`, and the comments in `REVIEW.md`; a line you changed in part passes; and a deploy page must list its guarded commands, even if there are none), the `signals` when there are any (each a command, which it does not run), the `scan` when a repository asks for one (its nights are days of the week), the `policies` when there are any (each page has an owner, a rule and only stages that exist, and no text left to replace), the `tools`, the `settings` (`.nightshift/nightshift.toml` must hold every setting the layer reads and none `ns` no longer reads), and the `hooks` (the settings of each harness must hold this version's hooks that hold a session to the checks and, with the factory, those for a supervising session, with a deploy page the one that asks before a guarded command, and none that is turned off). For the conventions chosen it checks the `workflow` of each and the `protection` of the default branch (classic branch protection and active rulesets, which together must require the check of each). In a repository with the factory it also says the `containment` (what holds a session that writes unattended, see "What a session is kept from"; this one never fails) and checks the `sessions` (a headless session must not start in Claude Code's [bare mode](https://code.claude.com/docs/en/headless), which skips the repository's instructions, hooks and skills; `ns` starts one without its hooks and ends it before it asks a model anything, so it costs no usage, and removes what Claude Code had begun to keep of it; a Claude Code that does not say how it started passes as not checked), the forge login, the labels, the `codeowners` file, the `runner` (when one is installed, its unit must match `[runner]` in the settings and the running `ns`), the `notify` command's program and the `env` values. It says how to fix any that fails, and exits 1 when one does. It changes nothing.

`ns init`, `ns doctor`, `ns repository sync` and `ns pin set` work on the checkout you run them in, be it the main one or a linked git worktree, so a setup made on a branch can be checked before it is merged. The commands that work on units, and the runner, read `.nightshift/nightshift.toml` from the main checkout, `[run.env]` among its settings, so a change to it in another checkout counts for them once its commit is in the main one. The pin is the exception: `version` is that of the checkout you run `ns` in, and `harness` that of the checkout the skills are written to. Not everything comes from the main checkout: `CODEOWNERS`, `REVIEW.md` and, for `verify` and `review`, the policies are read from the base branch, and `.nightshift/check` from the unit's own workspace, so a unit that changes its checks is held to the changed ones. That is why `.nightshift/check` and the scripts it calls need an owner in `CODEOWNERS` (see "Which changes wait for a person"). An installed runner works in the main checkout, so `ns doctor` compares it with the `[runner]` there, wherever you run it.

Harness sessions get the environment `ns` runs with, so where `ns` runs without a login shell (a runner, `systemd-run`, `nohup`, cron) a tool the check needs, such as `cargo` in `~/.cargo/bin`, may be missing from `PATH`, and every session would rediscover it. List those tools in `.nightshift/nightshift.toml`:

```toml
[check]
tools = ["cargo", "ctest"]
tools_timeout_seconds = 30
```

`ns doctor` runs `<tool> --version` for each one in its own environment and from the repository's root, as the sessions it starts get them, so a tool such as `./gradlew` is named relative to the root. It fails naming each tool that is not found, whose `--version` fails (with the first line it printed) or does not finish within `tools_timeout_seconds` (30 when not set; a whole number above 0). It does not run `.nightshift/check`. Without the list it says none is set and checks no tool. Run `ns doctor` the way `ns` runs (from the same service, job or shell) to see what its sessions see.

A repository with a web UI says which files are UI, and how to show their pages, so a change to them is looked at and not only read:

```toml
[ui]
paths = ["web/**"]
start = "npm start"
url = "http://localhost:3000"
setup = "npm run seed"
```

When a unit changes one of those files, `verify` starts the app and opens each page the change touches in a headless browser, going through the actions the unit names, and saves screenshots and the console's errors under `.ns/<unit>/screenshots/`. A repository whose own browser tests take screenshots sets `tests = "<command>"` instead, or as well, and `verify` runs those rather than driving the browser itself. The review sessions are shown the screenshots, and the change request's description shows them from the branch `ns-screenshots/<unit>`. `docs/STATES.md` says how each state uses them. `start` and `url` go together; `paths` needs them or `tests`.

A Claude Code session that drives `ns` for you loads `ns-supervise` once and can lose its rules when its context is summarised, so in a repository with the factory `ns init` and `ns repository sync` also install the hooks for that in `.claude/settings.json`. They call `ns`, and so change with the pinned version:

- `ns hook run session-start` runs when a session starts, resumes, is cleared or is summarised. It lists the open units that have a status, from `ns unit list`, and says to load `ns-supervise` before driving `ns`.
- `ns hook run pre-tool`, which also holds a merge to its checks, looks at more here. It refuses a push to an `ns/<unit>` branch (a refspec naming one, or a push with no refspec or only `HEAD` from one) and closing a change request whose head is an `ns/<unit>` branch of the repository itself, and asks you before an approval of a spec or a plan is recorded (see "What you approve") and before merging a change request labeled `needs-human-merge`, a merge through `gh api … pulls/<n>/merge` included, unless you approved it ahead of time and it is written in a form named below: `ns unit approve <unit>... [--note "<words>"]` approves those units' change requests until each merges, `ns unit approve --all --until <time> [--note]` approves every unit's until that time of day (one already past means tomorrow), and `ns unit approve --revoke <unit>...` or `--revoke --all` takes it back. No approval covers a change request from a fork, whatever its branch is called. An approval covers only a command that is nothing but approved merges, with no other command, variable or redirection in it. Each is `gh pr merge` with the number of the change request or its `https://` address in this repository, or with neither, for the one of the current branch, when it is the only one. It has no option but `--squash`, `--merge`, `--rebase`, `--delete-branch` (or `-s`, `-m`, `-r`, `-d`, each on its own) and `--match-head-commit <commit>`; every other form it reads is asked, `gh api` included, and so is each one while `GH_REPO` is set. A close is asked too when its form does not say for certain what it closes: `gh pr close` with one change request, `--comment <text>` and `--delete-branch` does, with nothing else in the command but others like it, and with no `$`, `>`, `<` or backtick in the text of the comment. A push, a merge or a close in a loop, a condition, a negation or a `{ … }` group is held to the same rules, and no approval covers a merge there. One with `--help` is no merge or close. A merge that is written in another form than those above and that the forge finds no change request for, such as one that names the variable of a loop, is asked. Approvals are kept in the `ns` state directory of this repository on this machine, never committed. Each merge an approval lets through is written to the run log as an `attention` entry of `merge_approved`, and so is one `ns` makes itself under `--merge`, and `ns unit list` and `ns unit show` give an open change request's `approved`. For a unit whose recorded base was refused ([`docs/STATES.md`](docs/STATES.md) says when), only an approval that names it and was given after the refusal counts. It reads only the command's own words, not quoted text, a redirection's target or a here-document that no shell is seen to run, so text that mentions `ns/<unit>` is not refused. Anything else that `git` or the forge cannot answer is let through. It catches a mistake, not a command that is hidden on purpose: it does not look into `eval`, `sh -c '…'`, a script or encoded text, nor behind a program that runs another, such as `xargs` or `timeout`.

Both do nothing in the sessions `ns` starts for units, which it marks with `NS_SESSION`, but for a merge whose checks have not passed and the commands of the deploy page (below), and `ns repository sync` run there leaves the settings as committed. `ns repository sync` and `ns pin set` replace the hooks an earlier `ns` wrote and leaves your own hooks and settings alone; commit what it changes. To turn these rules off, set this in `.nightshift/nightshift.toml` and run `ns repository sync`:

```toml
[supervise]
hooks = false
```

A value that is not `true` or `false` is an error.

### Commands a person must authorize

`docs/agents/deploy.md` ends with a block that lists the commands that deploy, publish or roll back, one to a line:

````markdown
```guarded
cargo publish
./scripts/deploy.sh production
git push origin v*
merge: release-please--*
```
````

A line is how the command starts, and whatever follows is guarded too. `ns` reads it as it reads a session's command: a variable set before it, its quoting and a comment after it do not count, and `*` stands for any text within a word. Options may stand between its words, so `cargo +nightly --locked publish` is guarded, and so is a dry run. `ns doctor` fails a line it could not match, and a second block, which is not read. `merge: <branch>` guards the merge of a change request from such a branch, for a project where that merge is the release; the merge of any other runs as before. When it is not known which branch is merged, because the forge does not say, the same command switches branches first, or the merge is not written in one of the forms an approval covers (see `ns hook run pre-tool` above), the merge is guarded. So `gh pr merge 34 --auto` is asked there whatever its branch is.

In a repository with this page, with the factory or only the framework, `ns hook run pre-tool` has Claude Code ask you before a session runs one of these. Your answer is the authorization: a session cannot give it, and `ns` keeps none. A `claude -p` session has nobody to ask, so [Claude Code refuses the command](https://code.claude.com/docs/en/headless). `ns` refuses it itself in the sessions it starts for units, and in the mode `bypassPermissions`, which may skip the question. What you type in a terminal of your own, and the merges `ns` makes itself, do not pass through it. Neither `[supervise] hooks = false` nor `[check] before_merge = false` turns it off; an empty block does.

It catches a mistake. It is not a barrier, because it reads the text of a shell command and nothing else. The same holds for a merge that is held to its checks, where the list does not say otherwise:

- It does not see a command that a script, an alias, a `Makefile` or a workflow runs, one a variable or `$(…)` stands for, or another spelling of the same action, such as `git push origin HEAD:refs/tags/v1`. List the script itself too.
- Each spelling of a push is a line of its own. `git push origin v*` does not cover `git push --tags`, `git push origin --tags`, `git push --follow-tags` or `git push origin main v1`, and `git push origin main` does not cover a bare `git push`.
- It looks behind `sudo`, `env`, `timeout`, `xargs`, `if`, `sh -c` and the like, but not behind `setsid`, `uv run`, `mise exec`, `nix develop -c` or `find -exec`, nor in text piped to a shell with `echo '…' | sh` or `bash <<< '…'`.
- The text of a here-document counts as commands only when the same command gives it to a shell: to `bash`, `ssh` or `sudo -i`, through a pipe, or by a file it is written to and that is then run, such as `./x.sh` or `bash x.sh`. In a text whose end is not quoted, `$(…)` and backticks count too. Any other text is not read, so it is not seen when another program runs it, such as `python3`, `make` or a script that was there before, when the file is run by a variable or a pattern (`bash "$f"`), or when it is run in the next command.
- Quotes and here-documents inside a `$(…)` or backticks can hide a guarded command, in there or after it: in `git commit -m "$(echo "can't")" && cargo publish` it is not seen. The hook is a safety net and not a wall.
- It looks a change request up in the repository the session is in, also when `-R` names another or a `cd` goes there first. For its checks it follows both, and asks when the command sets `GH_REPO`.
- Of `gh api`, it sees a `PUT` of `pulls/<n>/merge` and no other merge, such as a GraphQL mutation.
- It does not know of a check from elsewhere than GitHub Actions before the forge lists it. Once another check is listed, it does not wait for that one.
- It does not see a tool that is no shell, such as one of an MCP server. A merge by one is held to its checks when the tool's name says that it merges a pull request; you are asked when its input does not say for certain which.
- It does not know who says yes, and a `PermissionRequest` hook or a program that runs Claude Code can answer in your place.
- It does nothing on a machine without `ns`, or in a session started in a subdirectory, which does not read the repository's `.claude/settings.json`. A session can also change that file, or the page.

What must never happen needs a rule where it happens: branch protection, an environment that waits for a reviewer, or credentials that no session can reach.

To move a repository to a newer `ns`, install it, then run `ns pin set <version>` and commit the new pin.

For its own version, `ns pin set` also writes the skills, the hooks and the settings of that version. The JSON it prints names each file it wrote or changed, in the fields `ns init` uses. `doctor_failed` lists each check `ns doctor` now fails in the files of the repository, such as a deploy page without the block of guarded commands, and what to do about it; it says so on stderr too, and the move is made all the same. It is `null` when that was not looked at, as with another version. Run `ns doctor` for what depends on your machine and the forge.

### Settings

`.nightshift/nightshift.toml` holds every setting the repository's layer reads, each with a comment above it that says what it does and its valid values. `ns init` writes them all with their defaults: `harness`, `[conventions]`, `[check]` and `[init]` for the framework, and with `--factory` the rest. `ns repository sync` and `ns pin set` add the settings the file lacks, with their defaults, and remove the keys of these tables that `ns` no longer reads; a value already in the file is never changed, and your comments and order are kept. A key whose default is no value is a commented-out line that says what leaving it unset means; set it by removing the `#` and giving a value. A value in the file is the value used, even when it equals the default, so a later version that changes a default leaves your file as it is: `ns pin set` lists each key whose default changed, under `defaults_changed`, with the old default, the new default and the file's value, so you can choose. `ns repository sync` run in a unit's own session leaves the file as committed. `ns doctor` fails its `settings` check on a missing key or one `ns` no longer reads, and says to run `ns repository sync`. A file with every setting at its default looks like this:

```toml
# The harnesses that run the sessions: a list of harness names; only "claude" is supported.
harness = ["claude"]

[run]
# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.
# env = { SCCACHE_BASEDIRS = "{workspace}" }  # unset: they get only ns's own environment
# Free space the filesystem of the workspaces must have before a unit starts: a size such as "20G", a whole number and K, M, G or T; a unit below it waits.
# min_free_disk = "20G"  # unset: the disk is not looked at
# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.
max_attempts = 3
# Units that run at once in the repository, however they are started: a whole number of at least 1. A unit past it waits for one to end.
max_running = 1
# Whether a unit waits to start while another unit that shares one of its `area:` labels has started and not merged: true or false.
one_unit_per_area = true
# Whether a unit is rebased onto a base branch that moved when it resumes in build, verify or review and before each verify and review: true or false; false leaves the new base to ship.
rebase_on_resume = true
# Days a session's transcript is kept: a whole number; 0 keeps them for ever.
transcript_days = 7

[review]
# Review sessions that share the six review areas: 1, 3 or 6.
sessions = 3
# The most verifier sessions that check each finding of a review: a whole number; 0 turns the check off.
verifiers = 3
# Rounds a unit's review gets before its open findings go to a person: a whole number of at least 1.
max_rounds = 5

[merge]
# Paths whose changes `ns` merges only once two people have approved them on the forge: a list of patterns as `CODEOWNERS` writes them, read on the base branch.
# two_approvals = ["/billing/"]  # unset: no change needs two people
# Whether ship serializes merges, one unit at a time under a lock; a conflicting change request is rebased either way: true or false.
queue = true
# Whether a unit that a rebase conflict in ship sent back to build merges next, while the others wait for it in ship: true or false; false lets units merge in the order they are ready. Needs `queue = true`.
reserve_after_conflict = true
# Times the base branch may move while one change request is merged before the unit is stuck: a whole number of at least 1.
max_base_moves = 3
# What the risk classifier's answer on a change `ns` is about to merge does: "off" asks no session, "record" writes the answer to the run log, "hold" also leaves a change it holds for a person.
risk = "record"

[ship]
# Seconds ship waits for the change request's checks: a whole number above 0. `--ci-timeout-seconds` wins over it.
ci_timeout_seconds = 1800
# Whether ship runs the checks itself on a branch it rebased before it pushes: true or false; false leaves it to the change request's checks. false can spend CI time on a change that fails; true holds the merge lock for two runs.
recheck_locally = true

[conventions]
# Whether the title of each commit and change request is a Conventional Commit: true or false. `AGENTS.md` says what each convention asks, and the factory needs all of them.
# conventional_titles = true  # unset: nobody has answered, and `ns init` asks
# A workflow of the repository's own that checks the titles, in place of the one `ns init` writes: its path and the name its check reports.
# conventional_titles_check = { workflow = ".github/workflows/titles.yml", name = "Titles" }  # unset: the workflow `ns init` writes checks it
# Whether each change closes an issue: true or false.
# closes_issue = true  # unset: nobody has answered, and `ns init` asks
# A workflow of the repository's own that checks that each change closes an issue, in place of the one `ns init` writes: its path and the name its check reports.
# closes_issue_check = { workflow = ".github/workflows/closes-issue.yml", name = "Closes an issue" }  # unset: the workflow `ns init` writes checks it
# Whether a change request holds exactly one commit: true or false.
# one_commit = true  # unset: nobody has answered, and `ns init` asks
# A workflow of the repository's own that checks that a change request holds one commit, in place of the one `ns init` writes: its path and the name its check reports.
# one_commit_check = { workflow = ".github/workflows/commits.yml", name = "Commits" }  # unset: the workflow `ns init` writes checks it

[check]
# Commands the checks need, which `ns doctor` runs with `--version`: a list of command names.
# tools = ["cargo"]  # unset: no tool is checked
# Whether a session a person drives that changed files is told to run the checks before it finishes, by hooks `ns init` and `ns repository sync` install: true or false.
before_finish = true
# Whether a session is kept from merging a change request while a check on it, required or not, is unfinished, failed or cancelled, and told once to load `ns-sdlc-ship` first, by a hook `ns init` and `ns repository sync` install: true or false; with false a session can merge what CI has not passed, unless the forge requires the check.
before_merge = true
# Seconds `ns doctor` waits for each tool's `--version`: a whole number above 0.
tools_timeout_seconds = 30

[init]
# Whether `ns init` writes a change request template and issue forms in a repository that has none: true or false; false leaves them out for good.
templates = true

[ui]
# Globs of the files of the repository's web UI, whose change verify shows in screenshots: a list of globs.
# paths = ["web/**"]  # unset: no file is UI, and verify takes no screenshots
# The command that starts the app for verify to look at: a command line, set with `url`.
# start = "npm start"  # unset: the browser tests start the app
# The address of the started app: a URL, set with `start`.
# url = "http://localhost:3000"  # unset: the browser tests reach the app
# The command that makes the started app ready to look at, such as seeding an account: a command line.
# setup = "npm run seed"  # unset: nothing is run
# The command that runs the repository's own browser tests, which take the screenshots: a command line.
# tests = "npx playwright test"  # unset: verify drives a browser itself

[grades]
# Share of a week's tokens spent in retrospectives above which `ns grade list` marks the week: a percentage from 0 to 100.
retrospective_share = 25.0

[model]
# The model of every session without a key of its own: the harness's model name or alias.
# default = "<model>"  # unset: the harness's default model
# The model of triage sessions: the harness's model name or alias.
# triage = "<model>"  # unset: `default`, else the harness's default model
# The model of troubleshoot sessions: the harness's model name or alias.
# troubleshoot = "<model>"  # unset: `default`, else the harness's default model
# The model of build sessions: the harness's model name or alias.
# build = "<model>"  # unset: `default`, else the harness's default model
# The model of verify sessions: the harness's model name or alias.
# verify = "<model>"  # unset: `default`, else the harness's default model
# The model of review sessions: the harness's model name or alias.
# review = "<model>"  # unset: `default`, else the harness's default model
# The model of the risk classifier, one short session for each unit that `ns` may merge: the harness's model name or alias; the cheapest one that answers well.
# risk = "<model>"  # unset: `default`, else the harness's default model

[effort]
# The effort of every session without a key of its own: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# default = "<effort>"  # unset: the harness's default effort
# The effort of triage sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# triage = "<effort>"  # unset: `default`, else the harness's default effort
# The effort of troubleshoot sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# troubleshoot = "<effort>"  # unset: `default`, else the harness's default effort
# The effort of build sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# build = "<effort>"  # unset: `default`, else the harness's default effort
# The effort of verify sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# verify = "<effort>"  # unset: `default`, else the harness's default effort
# The effort of review sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# review = "<effort>"  # unset: `default`, else the harness's default effort
# The effort of the risk classifier: a level the harness has, for Claude Code low, medium, high, xhigh or max.
# risk = "<effort>"  # unset: `default`, else the harness's default effort

[retrospective]
# The model of the retrospective's session: the harness's model name or alias.
# model = "<model>"  # unset: the harness's default model
# Whether a merged unit is graded by the retrospective: true or false.
enabled = true

[supervise]
# Whether `ns init --factory` and `ns repository sync` install the hooks that hold a supervising session to ns-supervise: true or false.
hooks = true

[runner]
# Time of day the runner starts working through the units: like "22:00".
start = "22:00"
# Time of day `ns runner start` stops starting units: like "06:00".
until = "06:00"
```


## From an idea to units

In a session, tell the agent the idea and type `/ns-sdlc-intent`. It grills you on it and writes an intent: what is wanted and why, in your words, with no requirements and no design. A feature's says the problem, the proposed outcome, who and what is affected, the constraints and the open questions. A bug's says what happens, what should, how to reproduce it, the impact, the evidence and since when, with `Unknown` where you do not know. A description somebody already wrote stays as they wrote it. Once you approve the intent the skill files it with `ns unit new`, which sets its labels, or writes it to a file in a repository with no forge or no factory.

`ns-sdlc-spec` turns an intent into a spec, which you approve: the requirements, the design, what could go wrong, the concerns you should know of and an answer to each open question. `ns-sdlc-plan` then writes the plan: the slices in their order with the proof of each, the code that changes and the risks. The issue stays readable from top to bottom: its description is the intent, which `ns` never changes, and the spec and the plan are one comment each, edited in place. They start with `<!-- ns:spec -->` and `<!-- ns:plan -->`, and count only when someone on the team wrote them. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`.

When the work is too large for one change, the plan is a cut into child units instead. In a session, `ns-sdlc-plan` files them once you approve the titles, the cut and the order; `ns unit plan` leaves the unit as `status:waiting-for-human` with the cut in its plan, for you to approve in such a session.

`ns unit triage` sends an intent that does not say what passes or fails to `ns unit define`, which writes the spec with you, and a bug with no known way to reproduce it to `ns unit troubleshoot`, whose diagnosis is the bug's spec. `ns unit define` plans the unit too, and `ns unit plan` writes the plan of a unit that has none, or a new one after its spec changed. Both take a unit on only from `needs-triage`, `needs-define`, `ready-for-agent` or no status, and `ns unit define` also from `needs-repro`. A unit that is held, stuck or waiting keeps its status: the output has it as `status_kept`, with how to move on as `next`. They refuse a parent, a closed unit and a unit in progress, and write nothing when the unit became one, or when somebody edited its description, spec or plan, during the session.

### What you approve

You approve every spec, and the plan of a risky change: one that touches a path with an owner in `CODEOWNERS`, or that the risk classifier says does what `REVIEW.md` calls a risk. A plan that does not name its files counts as risky. `ns` plans nothing from a spec you did not approve and builds nothing from a risky plan you did not approve. Any other plan goes on by itself.

- **In a session**, say that you approve the spec or the plan you were shown. The session records it with `ns unit approve 12 --spec <fingerprint> --note "<your words>"`, or `--plan`, and the hook asks you to confirm it.
- **On the terminal**, `ns unit define` shows you the spec it recorded and asks `[y/N]`. `ns unit show 12` gives the text of both with their fingerprints, and `ns unit approve` takes one.
- **On the issue**, comment `/approve spec` or `/approve plan`, as someone on the team.

`ns unit approve 12` without `--spec` or `--plan` is another approval: of the merge of the unit's change request (see "Run it overnight").

An approval is for the text as it was. When the spec or the plan changes afterwards, the unit waits again, also in the middle of its run. One limit: `/approve spec` names no text, so it stands for the newest spec posted before it. When somebody on the team deletes the comment with that spec and an older one is still on the issue, your approval goes to the older one, and `ns` cannot see that. An approval through `ns` names its text and has no such gap. The same holds for a plan. Each approval is a comment on the issue, so the issue shows who approved what and when. The comment of `ns unit approve` names the account that `ns` acts as.

A small change can skip the spec, when its issue already says what passes or fails and it is not risky. `ns unit triage` and `ns unit plan` judge that and say on the issue that the spec was skipped and why. A risky one goes to `ns unit define`. Each judgement costs a short session of the risk classifier. It goes by the files the plan or the triage names, so a file left out is missed. A plan waits when any word of its text is the path of a file with an owner, also when it only mentions it, except for the pages under `docs/policies/` that its **Policies** paragraph says it applied. A path joined to text before it, as in a link to the file, `a/src/x.rs` or `$ROOT/src/x.rs`, counts when the base branch has the file. It does not see a file at the top that does not exist yet, a file named without its directory, a list in braces, a pattern, or, outside the items under `## What changes`, a path with a blank in it, but the merge is judged again, by the files that did change. When `CODEOWNERS` gives every file an owner, as with `* @ann`, any word with a slash that no later line frees makes a plan wait, `and/or` too.

`ns unit list --attention` lists what waits for you. Units that were ready before `ns` asked for approvals wait too: `ns unit triage <unit>` judges one with no spec, and a spec needs your approval.

Only a person approves, and `ns` holds sessions to that as far as it can:

- A session that `ns` starts cannot run `ns unit approve`, and its rules refuse to comment on an issue.
- A session you drive is asked to confirm, by the hook, before `ns unit approve --spec` or `--plan` and before a comment through `gh` that has the words of an approval. The hook reads the text of a command and nothing it stands for, so it misses an approval that is quoted for another shell, built from variables, kept in a file or sent by another program, and it sees nothing when you turned the hooks off. It catches a mistake and is not a barrier.
- When you and your sessions use one account of the forge, nothing on the issue tells your comment from one a session posted under your name. With an account of their own for `ns` (`ns forge set`) and the `gh` of your sessions, you can tell them apart, but `ns` does not: it takes `/approve` from any account on the team, that one too. An approval through `ns` names that account, and one you comment by hand names yours. Someone outside the team can approve nothing.

## Run your first unit

Pick a small issue with clear acceptance criteria, such as a typo or a missing test. Its number is the unit.

```bash
ns unit triage 12     # decides what it needs next and labels it; a clear one with no risk becomes status:ready-for-agent
ns unit run 12        # runs setup, then stops before build so you can look
```

When `ns unit triage` routes a unit, it also comments on the unit with the route, the labels it set and the reason, and names the version of `ns` that wrote it. Each triage adds a new comment, so the newest is the current reason.

`ns unit run` makes the unit's workspace beside the repository (`<repo>.workspaces/12`, on the branch `ns/12`), prints each move as a line of JSON (a move that produced something also carries `verdict`, `findings`, `artifact` or `sessions`, and the `waiting` event at a gate repeats them; `docs/STATES.md` says which move carries which), and keeps the unit's `status:` label up to date. It also assigns the unit and its change request to the account it acts as. Each `ns unit run 12` runs one state and stops before the next, so the first runs `setup` and stops before `build`; run the same command again to go on from where it stopped, through verify, review and ship. Each state leaves its notes in `.ns/12/` in the workspace. When it is done the change request is open and waiting for you to merge it.

Once you trust the loop, `--gates auto` goes through every state without stopping, and `--merge` lets `ns` merge a change whose checks pass:

```bash
ns unit run 12 --gates auto --merge
```

A unit that is too vague for `ns unit triage` to route to build goes to `ns unit define 12`, a session in which you and the agent work out a spec. `ns unit run 12 --fresh` throws the workspace away and starts over. A unit is blocked while an open issue blocks it, by GitHub's "blocked by" relationship or a `Blocked by: #a, #b` first line in its description (a line anywhere else that starts with `blocked by #n`, in any case and with or without the colon, blocks it too, unless it is quoted with `>`, and `ns unit list` notes that it is not in that form): `ns runner start` leaves it waiting, and `ns unit run` on a unit it has not begun prints the blockers and exits non-zero unless given `--ignore-blockers`; a forge that cannot say counts as not blocked. A unit whose spec or plan waits for your approval does not start either, and no flag starts it.

## Run it overnight

```bash
ns runner start --until 06:30
```

It triages the issues nobody has looked at, then takes the `status:ready-for-agent` ones and runs each unattended, one at a time or up to `[run] max_running` at once (below), starting no new unit after 06:30. Units already running finish. When nothing is ready before then, it waits and looks again every five minutes (`--poll-seconds`), triaging the issues filed meanwhile, so a unit filed, released or unblocked during the night runs that night; the night's summary lists those units. Without `--until` it ends once nothing is ready. A unit that gets stuck is labeled `status:stuck` and `ns runner start` moves on; pick it up with `ns unit run`. If two units in a row get stuck because the harness kept failing, not because their checks did, or two triage or troubleshoot sessions in a row fail because the harness did, `ns runner start` stops and exits non-zero; `--max-failures-in-a-row` changes the count and `0` turns it off. To try it on a couple of issues first, use `ns runner start --max-units 2`, which counts the units it starts however many run at once, or `--dry-run` to see the queue. To work only part of the backlog, narrow it with `--milestone`, `--type` and `--label`, such as `ns runner start --milestone v1.0 --type fix,perf`; `ns runner start --help` says what they match. They last for that run only, so a scheduled night is not narrowed. To keep a ready unit out of tonight's run, hold it with `ns unit hold 12`, which labels it `status:wait`; `ns runner start` skips it until `ns unit release 12` makes it `status:ready-for-agent` again.

`ns runner start` takes a lock for the repository: a second `ns runner start` there exits at once with a message and changes nothing, and a lock left by a process that died does not block the next run. Every run that gets the lock, by hand or from the runner, ends by writing a summary, `night-YYYY-MM-DD.md` (the date the night started) in the `ns` state directory (`.git/ns` with git), next to the run log. It lists the units merged, the merges an approval allowed, those waiting for a human and those stuck, each with its reason, says why the night stopped early when it did, and says so when no unit was ready. It gives the night's tokens by kind (`input`, `output`, `cache_read`, `cache_write`, never summed) and each unit's on a `Tokens:` line under it, over the sessions kept during the night; a session whose tokens cannot be read is mentioned and left out. `ns runner start` also prints the night's running total with each unit's line. A unit whose labels the forge could not give at the end is listed as stuck, never as merged.

### Run several units at once

`[run] max_running` in `.nightshift/nightshift.toml` is how many units run at once in the repository, 1 by default. It counts every unit, whether `ns runner start`, a session or a person started it: a unit has a place while a process runs it, as `running` in `ns unit list` says, and a process that dies gives its place back. `ns runner start` starts a ready unit whenever a place is free. An `ns unit run` that finds none prints which units it waits for and starts when one ends, in the order they began to wait and before any unit `ns runner start` would start. `ns unit stop` ends the wait.

`[run] min_free_disk`, such as `"20G"`, keeps a unit from starting while the filesystem that holds the workspaces has less free space than that; it waits and says so. Without the key the disk is not looked at. A value of either key that is not valid is an error, and `ns` stops before it runs anything.

```toml
[run]
max_running = 3
min_free_disk = "20G"
```

`ns` does not run two units about the same thing at once. A unit is about the areas its `area:` labels name; it takes them when its run first starts and keeps them until its change merges or it is closed, also while it is stopped, stuck or waiting for a person. Meanwhile `ns runner start` passes over a ready unit that shares one of them, says which unit and area it waits for, and starts the next that shares none; `ns unit run` on such a unit exits with an error, and `ns unit run --same-area` starts it anyway. `ns unit list` and `ns unit show` give what a ready unit waits for as `waits_for_areas`. A unit with no `area:` label never waits for this. `one_unit_per_area = false` turns the rule off (default `true`); a value that is not `true` or `false` is an error, and `ns` stops before it runs anything.

```toml
[run]
one_unit_per_area = false
```

Units that run at once can still change the same files. The merge queue rebases each onto what merged before it and sends one that conflicts back to `build`, so link units that would write the same thing and share no area with `Blocked by:` instead.

### Start it on a schedule

`ns runner install` writes a systemd user service and timer for the repository you run it in and enables the timer; `ns runner remove` disables and deletes them. Both can be run twice. The service is a `Type=oneshot` that runs `ns runner start --until <until>` from the repository's main checkout, with the absolute path of the `ns` that installed it, and its output goes to journald. After `ns runner start` it runs `ns grade improve` once. `ns runner install` prints where the summary files go. `ns runner stop` ends a running night once every unit it runs has ended, and `ns runner stop --now`, an interrupt or `systemctl --user stop` at once; either way a unit that was stopped is left to resume and the summary is written, as [docs/STATES.md](docs/STATES.md) says. `--now` also stops the units started outside the night. The times are in `.nightshift/nightshift.toml`, as a time of day; a value that is not one is an error and nothing is written:

```toml
[runner]
start = "22:00"
until = "06:00"
```

Both keys are optional and those are the defaults, a first guess. Only Linux with systemd is supported.

With `--merge`, `ns unit run` and `ns runner start` merge a change request once its checks pass, unless it touches a path that has an owner in `CODEOWNERS` or, once you turn that on, the risk classifier holds it (below). Then it is left ready to merge, labeled `needs-human-merge`, and the unit is `status:waiting-for-human`.

A held change request that a person approved with `ns unit approve` is merged by `--merge` too, once its checks pass, as one that is not held: `ns unit run --merge` merges a unit already waiting for a merge as soon as its change request is approved, and `ns runner start --merge` runs such a unit first, so the units it blocks run the same night. A unit's approval is used up by its merge; an all-units approval stays until its time. Each such merge is written to the run log as an `attention` entry of `merge_approved` and listed in the night's summary under "Merged with an approval". Without `--merge` an approval changes nothing, and a change request whose checks fail is never merged, approval or not.

### Watch what is running

A repository can name commands that watch what it runs, such as the CI failure rate, an error rate or a dependency audit. Each is a signal, in `.nightshift/nightshift.toml`:

```toml
[signals]
ci-failures = "scripts/signals/ci-failures.sh"
advisories = "scripts/signals/advisories.sh"
```

The command holds the threshold and says by its exit status what it found, so no model decides that:

| Exit status | Meaning |
|---|---|
| `0` | Healthy. |
| `110` | The threshold is crossed. What it printed on stdout is the evidence. |
| any other, killed, or not over in 10 minutes | It could not run. That is reported, and never taken for health. |

`110` was chosen because few programs give it when they fail, as they give `1`. It is not free of other meanings: on Linux it is the number of the error for a connection that timed out, and a script that passes such a number on is taken for crossed. So end the script with it only where the threshold was compared. For the failure rate of the last 20 workflow runs on `main`:

```sh
#!/bin/sh
set -eu
failed=$(gh run list --branch main --limit 20 --json conclusion --jq '[.[] | select(.conclusion == "failure")] | length')
[ "$failed" -le 4 ] && exit 0
echo "$failed of the last 20 workflow runs on main failed; more than 4 is too many"
gh run list --branch main --limit 20 --status failure
exit 110
```

`ns runner start` runs the signals first, one after the other, from the main checkout and whatever the night is narrowed to, and its summary says what came of each. `ns signal run [<signal>...]` runs them now, and `--dry-run` runs only the commands. For one that crossed, a session that only reads looks into it, and `ns` files one unit with a bug's intent and the evidence. It uses the model and effort of `troubleshoot`.

- **A person decides when it goes on.** The unit is `status:waiting-for-human`, which the runner leaves alone. `ns unit triage <unit>` starts a session that sends it on, or that answers `wontfix`, and then `ns` closes it as not planned.
- **The same problem is filed once.** While a unit of the signal is open, or the session finds another open unit that covers it, nothing is filed.
- **A dismissal holds.** A unit closed as not planned dismisses its finding, whether you closed it, best with a comment that says why, or `ns unit triage` did. The same output is then not filed again. For another output, and for one that is cut or had a secret taken out, the session is shown the dismissal and its reason and says whether it is the same finding. So print what crossed, and not only that something did. A unit that was closed as completed is filed again when the signal still crosses.
- **The evidence goes on the forge.** `ns` takes out what looks like a secret or an email address, which is a net and no promise, and quotes the rest as data. Print counts and messages rather than raw logs. What the command prints on stderr stays on this machine. The unit is filed in a public repository too, so a command that prints a fault somebody could use publishes it.

A command runs with your rights, as `.nightshift/check` does, so give its script and `.nightshift/nightshift.toml` an owner in `CODEOWNERS`. With a signal, `ns repository sync` also writes the skill `ns-sdlc-maintain`, which does the same work by hand: it measures the problem, proposes and files, leaves finding the cause to `ns-troubleshoot`, and changes nothing in what is running. A repository that names no signal has none of this.

### Scan the code again

Code that was fine when it merged can be looked at again, since what is around it changes and the models get better. A repository asks for a scan by naming the nights, in `.nightshift/nightshift.toml`:

```toml
[scan]
nights = ["sun", "wed"]
```

On a night that starts on one of those days, `ns runner start` scans one part of the code after the signals and before its units, whatever the night is narrowed to. One session reads the part for security faults and for drift from the coding standards, the review page and the policies that name `review`. Another session then checks each finding, the worst first. `ns` files at most three that are confirmed, each as a unit with a bug's intent, and says how many findings it left out: those past the third, those past the fifth check, those of a file in another part, those whose check gave no clear answer, and those `ns` could not read. The sessions only read. `ns scan run` does the same now, with no setting needed, and `--dry-run` only names the files.

- **It goes round the whole code.** The part follows from the date and the paths alone, so nothing has to be kept for it. The code is cut into 1, 2, 4, 8 or more parts, a power of two, so that a part is on average at most 256 KB, and a file's path decides its part. One night a week reads every file in as many weeks as there are parts, also while the code grows; more nights are faster. A night that is missed leaves its part for the next round. The code is every tracked file that is neither empty, binary nor a doc (`.md`, `.markdown`, `.rst`, `.adoc`).
- **What it costs.** A scan is at most 6 sessions, 1 that reads and up to 5 that check, not counting those started again after an error that can pass. One that finds nothing is 1 session, and each may take as long as `--harness-timeout-seconds` allows, an hour unless you say otherwise. They use the model and effort of `review`. The night's summary says what the scan read, filed and left out, and the sessions and tokens it used, which are not in the totals of the units. `ns scan list` prints the same for each scan so far, with its files and what became of each finding, so you can see what was read when, and which finding was taken for one that is known. That list is on this machine only. Losing it costs no more than a second scan on the same day.
- **A person decides when it goes on.** The unit is `status:waiting-for-human`, as one a signal files.
- **A possible security fault is not published.** Everyone who can read the repository can read its units. So `ns` asks the forge whether the repository is private, and unless the answer is a clear yes, which an internal one on GitHub is not, it files no finding that either session calls a security fault or gives no clear kind. Such a finding is withheld: it is one Markdown file under `withheld/` in the `ns` state directory, which only you can read, and it counts as one of the three. The event, the night's summary and stderr name the file and say nothing of what is in it. While the file is there, the finding is known and is not reported again: later sessions are told its file and lines, and no more, since what they answer may be filed. Fix it, or report it where only the right people read it, and then delete the file, which settles it: a later scan reports it again when it is still there. To dismiss it, keep the file, at a cost: while it is there, another security fault at or near the same lines can be taken for it and not be reported. `ns scan list` shows the place of each fault that was taken for a withheld one, so you can compare the two. A withheld finding whose text names no line that `ns` can read is matched by its title alone, and may be reported and withheld again. `ns scan list` ends with the files that wait.
- **The same finding is filed once, and a dismissal holds.** Both sessions are shown the open units and the findings that were dismissed, closed as not planned, with the reason of those in the same files or in a file that is gone. They say whether a finding is one of these, by what it is about and not by its line, and take it for the same when they cannot tell. So a scan can keep quiet about a new fault that looks like a dismissed one, rather than bring a dismissed one back. A finding that was left out is not remembered: it is found again when its part comes round. One whose unit was closed as completed is filed again when it is still there.

The secret and dependency scans of CI go on as they are: this scan replaces neither. Two sessions decide what is a security fault, and a model can be wrong, so read what a scan files in a public repository soon. `ns` takes out what looks like a secret, as for a signal. A repository without `[scan]` has none of this.

### Which changes wait for a person

`CODEOWNERS` is read as GitHub reads it. `ns` takes the first of `.github/CODEOWNERS`, `CODEOWNERS` and `docs/CODEOWNERS` that the base branch has, as the remote has that branch, so a change cannot free itself. The last line that matches a path wins, and a line with no owner frees its paths:

```
/.github/ @you
/.nightshift/ @you
/scripts/ @you
/scripts/README.md
```

`ns` does the holding, not GitHub, and who the owner is does not matter to it. GitHub's own "Require review from Code Owners" is not needed, and it locks a repository with one owner: `ns` opens change requests as you, and nobody can approve their own. A team can turn it on as well.

When in doubt, `ns` holds:

- With no `CODEOWNERS` on the base branch, every change waits for a person. To let every change merge, write one that holds the line `*`, with no owner.
- GitHub skips a line it cannot read, such as one with `!`, `[ ]` or an owner without an `@`. `ns` holds every change until the line is fixed, and says which one it is. It also does so for a pattern with `{` or `}`, or with a character that cannot be seen, which GitHub takes as it is written. It does the same for a file of 3 MB or more, and for one that is a link.
- A change to `CODEOWNERS` itself, in any of the three places, always waits for a person.

`ns` also holds a unit whose recorded base is not a commit of the base branch, as when a session moved it, or cannot be checked because the remote has no base branch or the main checkout is on no branch; only an approval that names the unit and was given after that covers it ([`docs/STATES.md`](docs/STATES.md) has the rules).

The file `ns init --factory` writes holds what decides that a change passes: `.github/`, `.nightshift/`, `.claude/`, the scripts `.nightshift/check` calls, `AGENTS.md`, `CLAUDE.md`, `REVIEW.md`, `CODEOWNERS`, the coding standards, `docs/agents/how-to-run.md`, `docs/agents/deploy.md`, `docs/policies/` and the files that accept a scanner's findings. It is yours to change. Add the scripts those scripts call, or a unit can loosen its own checks and merge without a person. When the repository already has a `CODEOWNERS`, `ns init --factory` leaves it alone and names what of that list it does not give an owner. It also names the scripts of `.nightshift/check` it could not find, for you to add. `ns doctor` fails when no `CODEOWNERS` is committed or `ns` cannot read it.

`CODEOWNERS` replaced `[merge] human_review`, and `ns` stops at a repository that still has the key. The patterns differ, so do not copy them as they are:

| In `human_review` | In `CODEOWNERS` |
| --- | --- |
| `docs/*`, where `*` crossed `/` | `/docs/ @you`; `/docs/*` holds only the files right in `docs/` |
| `src/*.rs` | `/src/**/*.rs @you` |
| `*.{js,ts}` | `*.js @you` and `*.ts @you`, a line each |
| `[]`, which held nothing | `*`, with no owner |

### Changes that need two people

A team can ask for two people on its riskiest paths, in `.nightshift/nightshift.toml`. It is off unless you set it, and then nothing below applies:

```toml
[merge]
two_approvals = ["/billing/", "*.sql"]
```

The patterns are those of `CODEOWNERS`, without an owner, and `ns` reads them on the base branch as the remote has it, so a change cannot free itself. A change to one of these paths waits for a person as one to an owned path does, and `ns unit approve` still lets `ns` merge it, but only once two people have approved the change request with a review on GitHub. The change request says why it needs them and how many it waits for.

- **What counts.** An approval of exactly the commit `ns` merges, from a person who may write to the repository, that no later review of theirs took back. One from a bot, from the account `ns` works as, or from an account that opened the change request or wrote a commit of it, also as a co-author, does not. An author whose email address belongs to no GitHub account cannot be told, so their approval counts. GitHub knows a bot by its kind of account, so a machine user with write access counts as a person.
- **A push asks for both again**, and so does the rebase `ns` makes before it merges when the base branch has moved. While one is missing, a night does not rebase the change, nor does `ns unit run --merge` once `ns unit approve` allows the merge, so the first approval is not lost to them. Any other `ns unit run` does. Where the base branch moves faster than two people review, set `queue = false` (below): `ns` then rebases only on a conflict.
- **Enough people.** `ns doctor` fails when fewer than two people could approve, and warns about a pattern that matches no file. In a repository with one maintainer nobody can, and the change request says so. A person can always merge by hand on GitHub, for `ns` only holds its own merges; add a rule of GitHub's to hold a person's too.
- **When in doubt, two.** A setting `ns` cannot read asks for two people on every change. While it names a path, a change to `.nightshift/nightshift.toml` needs two as well, or one person could take it out.

### The risk classifier

Paths say which files need a person, not which changes do. So before `ns` merges a change that no path holds, one more session reads `REVIEW.md` as the base branch has it and the change's diff, and says whether a person must look, with one sentence of reason. The session did not build the change, only reads, and works in an empty directory, where nothing the change wrote is read as instructions. A change that tells it the change is safe gives it a reason to hold.

`[merge] risk` says what the answer does:

- `"record"`, the default: it goes to the run log as a `risk` entry, and nothing waits, is labeled or is written on the change request for it. A session that fails, runs out of time or meets a usage limit is recorded as `failed`, and the change merges as before.
- `"hold"`: a change it holds also waits for a person.
- `"off"`: no session is asked.

It costs one session for each unit that `ns` is about to merge, recording or not, and one more when the unit comes back with another change; a rebase that leaves the change as it was costs none. A unit that waits for a person anyway costs none, nor does a run without `--merge`, nor a supervised run while it only records. A session gets five minutes, or the harness timeout when that is less, and one that the service's overload ended is started again. No unit waits for it but those that wait for this one to merge next after a conflict. Set `[model] risk` to the cheapest model that answers well.

To let it hold changes:

1. Say in `REVIEW.md` what the product is, where its risks are and what is costly to fix. A short description works better than a list of rules.
2. Run `ns replay run --risk`, which asks it about the units you already merged, and read which ones it would have held. When you do not agree with it, edit `REVIEW.md` and run it again.
3. Set `risk`:

   ```toml
   [merge]
   risk = "hold"
   ```

Then a change it holds waits for a person as one to an owned path does. Its change request is labeled `needs-human-merge` and its description says why, and `ns unit approve` lets `ns` merge it. An answer `ns` cannot read is a hold, and so is a session that fails or runs out of time; a usage limit stops the run, as in any state. A harness that does not start the session as `ns` asks stops the run whether or not the answer holds, before the merge and with nothing recorded. The risk classifier can only add a hold: it frees no path that has an owner. A hold is for the change it was given for, however often the unit runs or is rebased, and also when it was recorded before you set `"hold"`. When the unit comes back with another change, the risk classifier is asked again, and when that one passes and nothing else holds it, the reason comes off the change request, and so does the label if the risk classifier put it there.

### How `ns` merges

Before it pushes, `ns` rebases the unit's branch onto the base branch when that has moved, and, unless `[ship] recheck_locally` is `false` (below), runs `.nightshift/check` on the result. A conflict or a failing check sends the unit back to `build`; `verify` and `review` do not run again for a clean rebase. A unit that is going to merge (`--merge`, and nothing holds its change for a person) takes a lock on the repository before it fetches the base branch and holds it until it is merged or leaves `ship`, so units merge one at a time, each rebased onto a base branch that holds the one before. A unit that passed review and that a conflict there sends back to `build` merges next: the others wait for it in `ship`, without the lock, until it merges, is stuck, is stopped or is closed, and `ns unit show` and `ns unit wait` say which unit they wait for ([`docs/STATES.md`](docs/STATES.md) has the rules). `[merge] reserve_after_conflict = false` (default `true`) turns that off: units then merge in the order they are ready, and a unit a conflict sent back can be overtaken again. A unit waits for the lock without a limit; the wait for the change request's checks under it is bounded by the timeout for checks. It fetches the base branch again before the merge, and if a merge from outside `ns` moved it, the unit goes round again; the merge names the head commit the checks passed. `[merge] queue` serializes merges (default `true`); set it `false` for a repository with GitHub's own merge queue or one that wants units to ship in parallel. Then `ns` takes no lock, no unit waits for another, and nothing is rebased until the forge refuses a merge because the change request conflicts with the base branch, or a check that `verify` left a requirement to does not run and the base branch has moved: it rebases then, and handles the result as above, a clean rebase being pushed and its checks waited for again before the merge. `[merge] max_base_moves` is how many times the base branch may move, by merges from outside `ns`, while one change request is merged before the unit is stuck (default 3, a whole number of at least 1). A value of the wrong type or range is an error, and `ns` stops before it runs anything.

```toml
[merge]
queue = true
reserve_after_conflict = true
max_base_moves = 3
```

How many attempts a state may spend before its unit is stuck is `[run] max_attempts` in `.nightshift/nightshift.toml`. A rebase conflict caused by another unit's merge spends none. `--max-attempts` on `ns unit run` or `ns runner start` wins over it, and a repository that sets neither gets the built-in default, which `ns unit run --help` states. It must be a whole number of at least 1, or `ns` stops before it runs anything.

```toml
[run]
max_attempts = 4
```

How long `ship` waits for the change request's checks to finish is `[ship] ci_timeout_seconds` in `.nightshift/nightshift.toml`, for `ns unit run` and `ns runner start`. `--ci-timeout-seconds` wins over it, and a repository that sets neither waits 1800 seconds (30 minutes). It must be a whole number of seconds above 0, or `ns` stops before it runs anything.

```toml
[ship]
ci_timeout_seconds = 2400
```

`[run] rebase_on_resume` decides when a unit meets a base branch that moved while it was stopped or while it ran. With `true`, the default, a unit resumed in `build`, `verify` or `review`, and every unit before each `verify` and `review`, is first rebased onto the base branch's newest commit, and before `verify` and `review` the checks run on the result, so nothing is judged against a base that is gone; a conflict or a failing check sends it to `build`. Work that is not committed comes along and is left uncommitted, as it was, and a rebase a stopped session left unfinished is finished first. With `false` the unit goes on against the base it started from, and `ship` rebases it. [docs/STATES.md](docs/STATES.md) has the details. A value that is not `true` or `false` is an error, and `ns` stops before it runs anything.

```toml
[run]
rebase_on_resume = false
```

`[ship] recheck_locally` decides who tests a branch `ship` rebased onto a base branch that moved. With `true`, the default, `ship` runs the checks on the rebased branch itself before it pushes, and the change request's checks then run them again. With `false` it rebases, pushes and lets the change request's checks decide: a check of the change request that fails, after a rebase or not, sends the unit back to `build` with the names of the failed checks and the end of their output (for checks of GitHub Actions, the failed jobs' log), as a failing local check does; one CI itself failed and a rebase that conflicts are handled as with `true`. A unit waiting for a merge whose refresh stopped before its checks finished has them waited for on its next `ns unit run`. The trade-off: `false` spends CI time on a change request that would have failed locally, and `true` holds the merge lock for two runs of the checks, so every unit waiting for it waits for both. A repository with no CI checks has nothing to test the rebased branch with `false`. A value that is not `true` or `false` is an error, and `ns` stops before it runs anything.

```toml
[ship]
recheck_locally = false
```

A review looks at the change in six review areas: correctness, security, spec (every requirement implemented in full, nothing beyond it, and each departure from the plan named), tests, architecture, and docs and comments (the change's comments and docs are true, say why and not what, and the docs it makes stale are updated). `[review] sessions` in `.nightshift/nightshift.toml` sets how many harness sessions share them, one after another. With `3`, the default, the groups are behavior (correctness and security), requirements and tests (spec and tests) and maintainability (architecture, and docs and comments). With `6` each area has its own session, and with `1` one session reviews all six. Each session is shown only its own earlier findings that were not met. The review fails when any session ends `VERDICT: FAIL`, and passes only when all pass. More sessions find more and show which area missed what, and cost more subscription time. Any value but 1, 3 or 6 is an error, and `ns` stops before it runs anything.

A finding fails the review only once verifier sessions confirm it, so a wrong finding does not cost a build round. When a session fails, each of its findings goes to up to `[review] verifiers` new sessions (3 by default), none of them the one that raised it, each shown the finding, the unit, the build summary, the diff and the coding standards. They work by the skill `ns-verify-review`, which any session can use on the findings of a review, but only trace a finding through the code: they read the workspace at the same moment, so none may run what could change it. Each answers confirmed or not confirmed with a reason, and a majority confirms; a verifier that gives no answer counts as confirming. Only as many run as the result needs: with 3, two run first, and the third runs only when they disagree or one of them gives no answer. `review-<n>.md` keeps every finding with a `Verification:` line under it that says how many ran and how each voted, the build and the next review are told only the confirmed ones, and a session none of whose findings is confirmed passes. `1` is a single verifier and `0` turns the check off. The check is part of the review and costs no attempt, but each verifier is a harness session and uses subscription time. A value that is not a whole number of at least 0 is an error, and `ns` stops before it runs anything.

A review gets `[review] max_rounds` rounds (5 by default), counted over every run of the unit. It is the only limit on a failed review: a review that fails spends no attempt of `[run] max_attempts`, and the `build` and `verify` it sends the unit back to start their count of attempts again. When the review still fails in its last round, the unit is `stuck` with the reason `max_rounds`, and a comment on the unit lists the findings still open. A person decides: `ns unit run <unit> --decide accept` ships the change as it is and labels its change request `accepted-with-findings`, `--decide build --note "<what to do>"` sends it back to `build` with the note, and `--decide close` closes the unit. Without a decision `ns unit run <unit>` runs nothing, unless a person merged its change request: then the unit is taken over to `retrospective` (see `docs/STATES.md`). A value that is not a whole number of at least 1 is an error, and `ns` stops before it runs anything.

```toml
[review]
sessions = 3
verifiers = 3
max_rounds = 5
```

Each place a headless session starts can use its own model. `[model]` in `.nightshift/nightshift.toml` has the keys `default`, `triage`, `troubleshoot`, `build`, `verify`, `review` and `risk` (the risk classifier). A session uses its own key, then `default`, then the harness's own default model. All of a review's sessions use `review`. `--model <name>` on `ns unit run`, `ns runner start`, `ns unit triage`, `ns unit troubleshoot` and `ns eval run` beats every key for that command. A value is the harness's own model name or alias, passed through as it is; `ns` does not check that the harness knows it, and a name the harness rejects fails the session. A key `ns` does not know, or a value that is not a non-empty string, is an error, and `ns` stops before it runs anything. The run log records the model of each move out of `build`, `verify` and `review`, and `ns unit log` prints it beside each session.

```toml
[model]
default = "sonnet"
build = "opus"
review = "opus"
```

`[effort]` sets the effort of the same sessions, with the same keys and the same order: a session's own key, then `default`, then nothing, which leaves the harness its own default. For Claude Code a value is `low`, `medium`, `high`, `xhigh` or `max`; [its documentation](https://code.claude.com/docs/en/model-config#adjust-effort-level) says which models take which. `ns` stops before it runs anything when a value is none of these, or when the session's model is one of the few that `ns` knows not to take it, by its full name: Opus 4.5 and 4.6, Sonnet 4.5 and 4.6, and Haiku 4.5. For every other name, an alias such as `opus` and the harness's default model included, Claude Code decides: where the model does not take the effort set, it runs the session, without saying so, at the highest one below it that the model takes, or at none. It also runs at less when your organization or the `maxEffortLevel` setting caps it, and a `CLAUDE_CODE_EFFORT_LEVEL` in the `env` of your Claude Code settings beats `[effort]`; one in the environment of `ns` does not. An `effort` in the front matter of a skill or a subagent wins while that skill or subagent runs. The run log records the effort beside the model, as do `ns unit log` and the grade lines; these last two know only the effort `ns` gave a session, so not that of one a supervisor ran.

```toml
[effort]
default = "medium"
review = "high"
```

`ns unit list` shows where each unit stands in the morning. Each unit has a `running` field: `{"pid":..,"since":..}` (seconds since the epoch) while a process is running it, whether `ns unit run`, `ns runner start` or `ns unit grade` started it, and `null` otherwise. A unit labeled `status:in-progress` that no process is running also has `"stale": true`, which is what a crash leaves; no other unit has the field. A process killed without cleaning up shows as not running at the next read. Reading it never stops a run or keeps one from starting; `docs/STATES.md` says how. `ns unit show <unit>` shows one unit in full and changes nothing; [docs/STATES.md](docs/STATES.md) lists what it prints. What `ns unit run`, `ns runner start`, `ns unit grade` and `ns unit log --json` print, for a script that reads it, is the contract in [docs/EVENTS.md](docs/EVENTS.md). `ns unit stop <unit>` ends the run of a unit now, in the state it is in, and `ns unit run <unit>` resumes it there; [docs/STATES.md](docs/STATES.md) says how.

`ns grade list [--weeks <n>]` shows whether a change to the factory moved the grades. It reads `grades.jsonl` in the `ns` state directory and prints plain-text tables: each rubric's pass rate, with the number of grades in brackets, for each of the last `n` ISO weeks (8 without the flag, the current week included), and the same for each `ns` version that graded in those weeks. A week or version with no grades for a rubric shows `-`. When any grade records the model of its unit's last `build` session, a table by that model, and by the effort `ns` gave that session when it gave one, follows, with the number of grades in brackets and, under it, how many units it left out because their `build` session names no model; a unit that used several models is counted under its `build` model only. With no grades it prints one line saying so in place of these tables; the tables below come from the run log and are still printed. The next table, `Stages`, is described below. The one after it, `Review rounds`, shows whether units pass review sooner. It has one row for each of those weeks in which a review ended: the number of units whose first review ended in that week, the share of them that passed their first review and the share that passed by their second, the median rounds they took to pass (a unit that has not passed counts as not passed, with the rounds it has had so far, so a recent week can still change), and, under `not confirmed`, the share of the findings raised by that week's reviews that their verifiers did not confirm, with the number raised in brackets. A review that went wrong is not a round, nor is one that never began because the rebase before it conflicted or the checks failed on the rebased change; one that had the build summary rewritten and looked again is two; and a review after the first one that passed is not counted. The run log has not always held the verifiers' counts: only the reviews that logged them are in the last column, and it shows `-` for a week with none, or with no finding. Under `escaped defects` it shows how many defects found so far were introduced by the units merged in that week, how many units that is (those whose merged commit the run log holds), and the defects for each 100 of them. Those units are not the ones of the `units` column, so a week with a merge and no review has a row too. One of the last 4 weeks is marked `*`: it looks better than it is, for more of its defects may not have been found yet. Lines under the table say how many units and defects were left out, and why: units merged before `ns` kept the commit they merged as, and defects whose change or unit is not known or not one `ns` saw merge. `docs/STATES.md` says what counts as escaped. The next table, `Review findings`, is described below. The one after it, `Human wait`, says for the approval of what units waited: it has one row for each of those weeks, and each of `spec`, `plan` and `merge`, in which such a wait ended, with the number of units and the median and 90th-percentile wait in hours (interpolated between the two nearest). In the `spec` and `plan` rows `units` counts approvals, so a unit whose spec was approved twice counts twice. The wait for a spec or a plan runs from the last change of its text to a person's approval of it, and for a plan no earlier than the approval of its spec; one that `ns` cleared waited for nobody. It is known once a session works from the text, so a unit that still waits is not counted. A unit's wait for its merge runs from its first `not_merged` line in the run log to the `merged_at` that is recorded when `ns` finds the change request merged or merges it itself, and is counted in the week of `merged_at`; a unit with no `merged_at` is not counted, and with no unit counted the table is left out. A last table, `Cycle time and tokens`, has one row for each of those weeks in which a unit was merged, by the week of `merged_at`, or of its move into `retrospective` when an older `ns` merged it and kept no `merged_at`: the number of units, the median and 90th-percentile cycle time in hours (from the unit's first move in the run log to that merge, so time `stuck` or waiting for a person is in it) and the median and 90th percentile of tokens, a unit's tokens being input plus output over the sessions its latest grade line records, cache reads and writes left out. A merged unit with no token data is left out of the token figures only, and a line says how many. Under it, one line for each week gives the tokens of units that never merged (no merge in the run log, last move into `stuck`, which a closed change request ends in) in the week of their last move, read from the transcripts still kept (`[run] transcript_days`), so it covers kept transcripts only. The cycle table's last column, `retro share`, is the tokens of the sessions with state `retrospective` as a percentage of the tokens of all the sessions of the week's units, one share for the week and not a median; a unit with no token data is left out of it, and a unit that never merged has no retrospective. A week whose share is above the level is marked `*`, and a line under the table says the level. `[grades] retrospective_share` in `.nightshift/nightshift.toml` sets the level, a percentage from 0 to 100 (25 by default, a first guess); a value outside that is an error and nothing runs. `--json` prints one JSON line for each rubric and period, one with `"kind":"model"` for each row of the model table (`period` is the model and `effort` the effort, `null` when none is recorded), one `{"kind":"model_left_out","units":n}` line when some unit was left out of it, one with `"kind":"stage"` for each number of the `Stages` table (`stage`, the number of `units`, and how many of them, or how often: `went_on`, `changes`, `departed` or `passed_first`), one with `"kind":"review_rounds"` for each row of that table (`units`, `passed_first` and `passed_by_second` are numbers of units; `findings`, all that were raised, and `not_confirmed` are `null` for a week without the verifiers' counts; `median_rounds` is `null` when `units` is 0; `merged` is the units merged in the week, `escaped` the defects they introduced, `escaped_per_100` is `null` when `merged` is 0, and `escaped_recent` is true for a week marked `*`), one with `"kind":"escaped_left_out"` when something was left out (`units`, and the defects by reason: `of_such_units`, `not_known`, `no_unit` and `forge_silent`), one with `"kind":"finding_outcomes"` for each row of the `Review findings` table (`areas`, the number of `findings`, how many were `fixed`, `wrong`, `accepted` and `unknown`, and `few`), one with `"kind":"human_wait"` for each `merge` row of the `Human wait` table and one with `"kind":"approval_wait"` and `approval_of` for each other row, one with `"kind":"cycle"` for each row of the cycle table (`median_tokens` and `p90_tokens` are `null` without token data; `no_tokens_units` counts the units left out; `retro_share` is `null` without token data, and `retro_level` and `above_level` carry the level and whether the week is above it) and one with `"kind":"unmerged_tokens"` for each never-merged line, instead. It changes nothing and starts no session.

`Stages` has one number for each stage, to show which one costs the most rework. A stage with no unit in a week shows `-`, and each number says how many units it is of.

- **intent went on**: of the units the team filed in the week, the share that went on to be specified, planned or built. One closed as not planned or as a duplicate did not. One that is still open counts once it is ready, held, in progress, stuck or split.
- **spec changes**: how often the spec of a unit changed after its first build began, by the week that build began. `ns` looks before each `build`, `verify` and `review`, so two edits between two sessions are one change.
- **plan departed from**: of the units with a plan, the share for which a review listed a departure from it, by the week of the first review that says so or not.
- **build passed first**: the share whose checks passed the first time `ns` ran them after a build, by that week. A repository with no `.nightshift/check` has none.
- Verify and review have the `escaped defects` of `Review rounds`.

Only the first needs the forge, which is asked once, for the units that changed in those weeks. With no answer it shows `-`, stderr says why, and the rest is printed as usual. The others, and the waits for a spec and a plan, are in the run log, which holds specs, plans and departures only from the version of `ns` that began to record them.

`Review findings` shows how often the review was right, by the week a unit was done and the review areas of the session that raised the finding. Sessions that share areas are counted together, since a finding does not say which of them it is about: set `[review] sessions` to 6 to have each area apart. A `*` marks a row with too few findings for its shares to say much. No session is asked anything for it:

- **fixed**: a later review gave it the status `Fixed`.
- **wrong**: at least half of its verifiers rejected it, or a later review gave it the status `Withdrawn`.
- **accepted**: the last review raised it or left it open, and a person had the change ship as it was, with `--decide accept`. A finding a review gave no clear status is left open too.
- **unknown**: none of these, such as a finding still open when its unit was closed, or one an older `ns` had reviewed, which asked for no status by name. `ns` does not guess, so the real share of each of the others is at least the one shown.

It cannot tell a finding that was mistaken from one about something intended or one that did not matter: those are among `wrong`, when the verifiers rejected them, or `accepted`. The findings themselves are in `findings.jsonl` in the `ns` state directory, written when a unit's merged workspace is cleaned up or the unit is closed with `--decide close`. A finding can describe a security fault, so only you can read that file, no session is given it, and `ns` prints none of its text. A unit left `stuck`, or started again with `--fresh` before it was done, keeps none of those reviews. `ns` never deletes anything from `findings.jsonl`, so what it says of a fault stays on this machine until you delete the file, which is safe: only this table reads it.

`ns grade improve [--since <days>] [--dry-run]` turns the grades that did not pass in the last `days` days (7 without the flag) into units that fix their cause. A person runs it by hand, or the runner does after `ns runner start`; `ns runner start` itself never does. When some rubric has failures from at least 3 different units, one read-only harness session groups them by cause and proposes up to 3 units, each with a Conventional Commits title and a brief (an intent, with the sections `ns-sdlc-intent` gives a feature) that cites the units and grades behind it and names the layer to fix: `code`, `check` or `prose`, the highest that removes the whole category. A unit that names one of the repository's own skills also says what a change to a skill with cases under `evals/` must show. Each unit's description starts, after the disclosure, with a marker `<!-- ns:improve <rubric> <cause> -->`, and a cause whose marker an open unit already carries is not filed again. A filed unit has the `type:`, `priority:` and `area:` labels the repository has and `status:needs-triage`, never `status:ready-for-agent`, so a person looks first. In an ordinary repository a proposal changes only what the repository owns (`docs/agents/*`, `AGENTS.md`, the coding standards, `.nightshift/check`, lint rules, tests and code); a cause that lies in a skill is filed under "For the skill's owner" with no change to the skill. `ns` prints one JSON line for each unit as soon as it is filed, or with `--dry-run` for each it would file, which files nothing; with nothing to propose it prints `{"improve":"nothing to propose"}`. It edits no file and opens no change request.

Every headless session leaves its transcript, what the agent read and ran and not only its final text, as `transcripts/<unit>/<state>-<n>.jsonl` in the repository's `ns` state directory (`.git/ns` with git). It outlives the unit's workspace. `ns unit log <unit>` shows it; `--state` and `--last` narrow it, and `--json` prints each message as a JSON line (see [docs/EVENTS.md](docs/EVENTS.md)). A session is typically tens of kilobytes to a few megabytes of JSON, and a unit that goes round `build` many times keeps one for each, so `ns unit run` and `ns runner start` delete transcripts last modified more than `[run] transcript_days` days ago, in `.nightshift/nightshift.toml`. Without the key they keep a week's; `0` keeps them for ever. Deleting `transcripts/` is safe; `ns` only reads it for `ns unit log`.


Once `ship` has merged a change, the `retrospective` state looks back at the unit and grades it on four default rubrics (`efficiency`, `redundant-tests`, `verbosity` and `followed-the-brief`, the files in `rubrics/`) and on the repository's own. A repository's rubrics are files `docs/agents/rubrics/<name>.md`, read from the unit's workspace: a file named like a default replaces it, any other name adds a rubric. A file starts with front matter holding `name` (the file's name without `.md`) and `pass` (a number from 0 to 1, the lowest score that passes), then a body that says what to judge and gives a scale of labelled values from 0 to 1. A file that is not valid is left out of that retrospective and the run log says why; `ns check` fails on one, naming the file. Each grade is appended as a JSON line to `grades.jsonl` in the `ns` state directory (`.git/ns` with git), next to the run log, and is never pruned. A retrospective that goes wrong is logged as skipped and never sticks the unit. A change request left for a person is graded the first time `ns unit run <unit>` or `ns runner start` finds it merged (`ns runner start` runs such a unit as a unit of the night, before its queue and again between units, so one merged during the night is graded and its workspace and branch pruned before the next unit starts; `ns unit wait` reports it as `merged`), or when you run `ns unit grade <unit>`, which prints `{"unit":..,"retrospective":"graded"}`, `"skipped"` when the retrospective kept no grade (it is disabled, or its session failed; the run log says why, and `ns unit grade` can be run again), or `"already_graded"` when the unit has grades and nothing ran; `docs/EVENTS.md` describes the line; it fails when the change request has not merged or the workspace is gone. A unit is graded once. `[retrospective]` in `.nightshift/nightshift.toml` sets `enabled` (default `true`) and `model` (default: the harness's own). `docs/STATES.md` has the rest.

Before it grades, and also with grading disabled, the same state keeps in `grades.jsonl` which change introduced the defect the unit fixed (see `docs/STATES.md`), and checks what only the merge could show, such as a workflow run on the base branch. `verify` lists those requirements as outstanding without counting them against the unit. One that fails becomes a new unit, and one that cannot be checked is named in the `merged` notification (see `docs/STATES.md`).

```toml
[retrospective]
enabled = true
model = "opus"
```

`ns eval run review` runs the review that ships on the known cases in `evals/review`, and reports how often it finds the defect each case names, so you can tell whether an edit to the skill helped. Each run is a first review: the sessions `[review] sessions` sets, then up to `[review] verifiers` verifiers for each finding of a session that failed, as in `ns unit run`. It does not have the build summary rewritten and judged again, which `ns unit run` does when only the summary is wrong. `--model` runs the cases with another model and `--effort` at another effort, to compare models or efforts on the same cases; with `--against` both sides get them. It makes real harness calls, so it uses subscription time.

It prints one JSON object. `model` and `effort` are the ones the sessions were given, `null` for the harness's own. Each case has its `verdicts` and three counts: `matches` for the runs that were right, `wrong` for those that were not, and `errors` for runs that went wrong themselves (a session that failed, ran out of time, read outside its case or gave no verdict, an `ERROR` verdict, or a review session that failed with no finding that can be read). A run of a case that names its defect is right only when a finding of that defect was confirmed, so a `FAIL` for another reason is not; any other case goes by the expected verdict. It exits 0 when every run matched, and 1 otherwise. A usage limit ends the runs there: the report then has `"stopped":"usage_limit"` and the `reason`, holds what was counted so far, and the run the limit cut off is in no count. So does a session that did not start as `ns` asked, with `"stopped":"harness_unfit"`.

A review case that names its defect, or that expects `PASS`, has four more counts. `caught`, `missed` and `rejected` are the runs in which a finding of the defect was confirmed, no finding was of it, and the review found it but the verifiers rejected it. `false_confirmed` is the number of findings that were confirmed and are not of the defect; where the case expects `PASS` that is every confirmed finding. `findings` has each run's findings with the verifiers' votes, and says of each whether it was taken for the defect. A finding is of the defect when the files and lines it gives for itself (the first line of it that has a `file:line`) meet the ones the case names. No model judges that, so you can check it by looking, and it is wrong in two ways: another finding at the same lines counts as the defect, and a finding of the defect that gives another place counts as a miss and a false one. A `false_confirmed` finding can also be a true one that the case does not name. So read `findings` before you trust a count that surprises you. A case that expects `FAIL` and names no defect has none of this. A finding is read by its `Fix level:` line, as in `ns unit run`. A review session that ends in `FAIL` with none makes the run an error, with the reason on stderr, because it may have named the defect in a form `ns` cannot read. So `--against` a review skill from before that line was asked for is `unclear`, not `better`.

A run of a case takes the review sessions plus, for each finding, as many verifiers as settle it: with the defaults 3, and 2 or 3 for each finding, so 5 or 6 when one session finds one defect. nightshift's own 15 cases at 3 runs each take 135 review sessions, and 72 to 108 verifiers if the 12 cases with a defect get one finding a run and the others none.

`--against <commit>` runs each case also with the skill as it was at that commit, to show whether a change to the skill helped. Both texts come from the repository's `skills/` and, when it has them, the rules for a unit in `cli/prompts/`, so the newer one is the files as they are now, committed or not and with no rebuild. For a review that is also the text its verifiers are told, `ns-verify-review`; with a commit from before that skill, the verifiers of both versions are told what it says now, and stderr says so. Each case then has its counts under `against` and `now`, and a `change`: `better`, `same`, `worse`, or `unclear`, with the reason in `why`. Only `matches` decides it: for a case that names its defect, that is `caught`. `missed` and `rejected` are two ways not to catch it, and `false_confirmed` decides nothing there, since such a finding may be true; the case's line on stderr says when that count differs, so look at it. On a case that expects `PASS`, a false finding makes the run wrong, so it does count. A case is `better` or `worse` only when `matches` is at least two runs apart. One run apart is `unclear`, because a skill that did not change often gives that by chance: repeat that case with `--case` and more `--runs`. A case is also `unclear` when a run of either side went wrong or was not made. It exits 0 when no case is `worse` or `unclear`; it does not check that some case is `better`, which the coding standards also ask of a change in behaviour. It also prints a line for each case on stderr as it ends. It takes about twice the sessions, and it refuses to start when the two texts are the same.

A case's session does not get the expected verdicts. It runs in a temporary copy of the repository's tracked files that has no `evals/`, no file of the skills in its prompts or their rules, no hook of `ns` (one would write the installed skill back) and no history (a verify case runs in its own fixture), and it is kept from your files and from the repository `ns` runs from:

- The harness refuses its file tools every other directory, and it has no skills, no MCP servers and no web tools. When its tool calls show that one of these read elsewhere all the same, the run is an error and stderr names what was read.
- An intent, spec or plan session has no shell. A review or a verify session runs its commands in Claude Code's [sandbox](https://code.claude.com/docs/en/sandboxing), which hides your home directory, but for `~/.cargo` and `~/.rustup`, that repository, and `/tmp`, `/var/tmp` and `/run`, and which refuses network connections.

This is no boundary against a session that means harm. A command can read what is anywhere else, such as `/etc` or a second checkout in `/data`, and `ns` does not check what commands read. Unix sockets are not closed: on Linux those in the hidden directories, such as Docker's in `/run`, cannot be reached, but one elsewhere can, and a service behind it may read files or reach the network for the command. Your own `CLAUDE.md` and hooks still load, and what your Claude Code settings open, such as `sandbox.excludedCommands`, is open here too.

On Linux the sandbox needs `bubblewrap` and `socat`. Without them Claude Code does not start a review or a verify session, and each run is an error. Where the sandbox starts and can run no command, the runs stop with `"stopped":"harness_unfit"`.

In the nightshift repository itself, the copy still holds `cli/src/commands/eval.rs`, whose tests name each shipped verify case with its verdict; a session is not told the name of its case.

`ns eval run verify` does the same for the verify skill on the cases in `evals/verify`, with the same flags and report; `--model` beats the `verify` key of `[model]`, and `--effort` that of `[effort]`. Each case is a small repository in `repo/`, which each run copies into a new temporary directory and makes a repository with one commit, and the run is scored on its own `VERDICT:` line (the second verification after an INCONCLUSIVE is not replayed). A case holds only commands that are deterministic and need no network. Cases are written by hand (see `evals/verify/README.md`). Each run is a real harness call, so it uses subscription time, and a verification runs commands, so a case costs more than a review session.

`ns eval run intent`, `ns eval run spec` and `ns eval run plan` do the same for the skills that work with a person, on the cases in `evals/intent`, `evals/spec` and `evals/plan`, with the same flags. A script stands in for the person, so nobody has to be there, and each run is one conversation in a copy of the case's small repository. The text it ends with is checked point by point: what a right one holds, and what it must not, such as a requirement nobody asked for or a design in an intent. `ns` checks a point that is a phrase itself, and one more session, which sees only the text, answers the ones that are questions. A run is right when every point is. The report counts the points that were `missing` and those that were `unwanted` over all runs, and `points` has them for each run with the reader's answers and the text, so read those before you trust a count that surprises you. The `default` key of `[model]` and `[effort]` applies. The sessions can read the case's repository and have no other tool. They have the skill as a person's own session has it, without the rules for a unit in `cli/prompts/`, so `--against` does not see a change there. A run takes 4 to 7 harness calls; nightshift's own 16 cases take 64 to 91 at 1 run each. `evals/README.md` says how a case is written.

`ns eval add <commit> <unit> <case> [--expect <PASS|FAIL>] [--defect <location>]...` writes the change a commit made, and the unit it was for, as a new case in `evals/review`. Use it after a defect got past review and was found later: the change that carried it becomes a case, so the next edit to the skill is checked against it. `--expect` is `FAIL` when absent. `--defect <file>:<first>-<last>` names where the defect is, once for each place a finding of it may give; without one the case goes by the verdict alone. `evals/review/README.md` says what the files of a case hold. It writes nothing and fails when the case already exists, the commit is not found or the unit cannot be read. It prints one JSON line naming the directory; read the case and commit it.

`ns eval suggest [--weeks <n>] [--rounds <n>] [--json]` lists the units merged in the last `--weeks` ISO weeks (8 by default) worth keeping as review cases, so you know which to give to `ns eval add`. A unit is listed when review sent it back to `build` at least `--rounds` times (2 by default), when it was `stuck` before it merged, or when one of its grades did not pass. It is also listed, whenever it merged itself, when a unit that merged in those weeks fixed a defect it introduced, and the reason then names the commit to give to `ns eval add`. Each line gives the unit's number and title and the reason for each signal, and units with more signals come first. A unit whose title is already on the first line of a case's `unit.md` in `evals/review` is marked as a case. It reads the run log, `grades.jsonl` and the forge (for titles), changes nothing and starts no session. It does not find a defect whose fix named no commit, or a commit of no unit; add that one by hand with `ns eval add`.

In a repository that has a directory `evals/review`, `ns` adds such cases itself. That directory is the only setting: the first case a person adds with `ns eval add` turns it on, `[retrospective] enabled = false` turns it off, and a repository without the directory gets no case and no session for one. Turn it on where somebody runs `ns eval run review` after a change to `REVIEW.md`, the coding standards or the model, for that is what the cases are for; elsewhere they are only files nobody reads. After the fix of a defect has merged and is graded, `retrospective` takes the change that introduced it, when a review of `ns` passed that change, and one session that only reads says whether it makes a fair case and at which lines the defect is. That is one session for a defect, on the `review` model, or two when the first goes wrong; one `retrospective` looks at three defects at most, and holds up no merge. The fix of a defect can be a revert.

The cases reach the repository in one change request, from the branch `ns-eval-cases`, with a unit it closes. `ns` never merges it and nothing builds the unit: a person reads each case and merges, deletes one, or closes both to refuse them all. While one is open, the next cases wait in `eval-cases/` in the `ns` state directory and go together into the one after it. `ns` does not propose a change again that it proposed before. It never overwrites a commit it did not push itself: when it finds one on the branch and no change request is open, it says so and proposes nothing until a person deletes the branch. A case whose push is refused twice, as by a push hook, stays in `eval-cases/` and holds up no other; `ns` then says on stderr which case it is and where its files are.

A defect is left out, with the reason in the run log (`ns event list`) and on stderr, when no review of `ns` is known to have passed the change, when the change is a case already or its diff is over 40 KiB, when one of the two units is from outside the team, when the session finds that a reader could not see the defect in the change or gives no lines the diff shows, and when it may be a security fault and the forge says that the repository is not private. When the forge cannot say, such a case waits on this machine, and `ns` asks again. A case holds the unit, the commit's words and the diff as they were, without what looks like a secret. In a public repository those are public already.

`ns replay add <unit> <case>` keeps a past unit as a case in `evals/replay/<case>/`: `unit.md` holds the unit's title and body from the forge as they are now, so a later edit of the issue or an outage of the forge does not change the case; `base` holds the commit its merged change was made on, which does not hold the change: the last commit the change request's branch has in common with the base branch as it was just before the merge, found from the change request on the forge and not from the `base` of the unit's grade lines (`docs/STATES.md` says what older lines hold there); `unit` holds its number, for the cost estimate. It writes nothing and fails when the case exists, the unit cannot be read, the unit has no grade line, its newest change request has not merged, or that commit cannot be found. It prints one JSON line naming the directory.

`ns replay run <model>... [--effort <level>]... [--runs <n>] [--case <name>] [--harness-timeout-seconds <n>] [--yes] [--max-runs <n>] [--json]` replays each case in `evals/replay` on each model, at each `--effort` when any is given, `--runs` times (3 by default), to choose which model does which state from this repository's own past work. A replay makes a workspace on the case's `base` commit, runs `build` there with the case's brief and the model, runs the repository's checks on the result, and then runs a read-only session that grades the change by the rubrics in force, as the retrospective does. It passes when the checks pass and every rubric passes; a session or the checks running past the timeout is a fail, and so is a replay whose build fails the checks (its grading session is then not run). The workspace is removed afterwards, also after a failure. Only `build` is replayed, and neither the replayed changes nor the sessions' transcripts are kept. For each model and effort it prints the number of replays, the pass rate, the lowest and highest pass rate over the runs (a run is one pass over all cases) and the median tokens of a replay (input plus output, both sessions), or one JSON line with the same figures with `--json`. It exits 1 when the cases cannot be read, a case's commit is not in the repository, or a session hits the usage limit, and otherwise 0 whatever the pass rates are. It picks no model: read the table and set `[model]` and `[effort]`. It changes nothing in the repository it is run from and touches nothing on the forge.

A replay costs subscription time: a build session, which is the cost of a whole `build`, and a grading session. Before it starts, `ns replay run` prints on stderr how many sessions it will run and an estimate of the tokens, taken from the tokens the grade lines record for each case's unit (all of that unit's sessions, so it is an upper bound), and counts the cases with no recorded usage as unknown. It then asks `Start? [y/N]`; `--yes` skips the question, and without a terminal and without `--yes` it refuses to start. `--max-runs <n>` refuses to start when it would run more than n sessions.

`ns replay run --risk [<model>...] [--unit <n>]... [--runs <n>]` replays the risk classifier instead, to see what it would have held before `[merge] risk` lets it hold anything. It asks about each unit in the run log whose change request merged, or only those `--unit` names, once each unless `--runs` says otherwise, needs no case in `evals/replay`, and works whatever `[merge] risk` is. It uses `REVIEW.md` as it is in your checkout, so you can try an edit, `[model] risk` when no model is named, and `[effort] risk`. A unit whose files have an owner in `CODEOWNERS` as it is now is counted and not asked about. It costs one session for each unit, model and run, prints how many before it starts, and takes `--yes`, `--max-runs`, `--harness-timeout-seconds` and `--json` as above. Each answer is printed as it comes, as `hold` or `pass` (or `failed`) with the unit, its title, the reason and the change request's address, and then, for each model, how many it held. Whether each hold is right is for you to say: read them against the change requests. It changes nothing in the repository, the run log or the forge.

## What a session is kept from

A session that `ns` starts and that may write (`build`, `verify`, a troubleshoot, the check after a merge, an eval) runs in Claude Code's [auto mode](https://code.claude.com/docs/en/permission-modes), not with its permission checks off. A classifier reviews what the session does, and what it blocks is refused, not asked, so the session goes on without it. A session that only reads, such as a review, runs in plan mode, where the same classifier reviews its commands. On top of that `ns` passes rules to both that refuse:

- every `git push`; merging, reviewing or editing a change request; publishing a package, an image or a release; and on the forge, editing a unit or commenting on one, starting a workflow, setting a secret or a variable, and renaming, archiving, deleting or editing the repository;
- the commands of `ns` that can lead to a merge or to a less strict review: `ns unit approve`, `ns unit run`, `ns runner start`, `ns runner install`, `ns session start`, `ns session end`, `ns pin set` and `ns self install`, and the older `ns run`, `ns auto` and `ns upgrade`;
- reading credential files, such as those in `~/.ssh`, `~/.aws` and `~/.config/gh`, and Claude Code's own login;
- writing where `ns` keeps its state, its machine settings and its installed versions.

`ns` itself refuses more of its commands, however they are started, wherever `NS_SESSION` marks a session it started: those, and every other one that files, holds, releases, starts or stops anything, or changes its settings or version. Such a session can still read (`ns unit list`, `ns unit show`, `ns event list`) and run `ns check` and `ns eval run`, whose own sessions have the same rules. In a repository pinned to a version from before 0.19.0, whose sessions are not contained, `ns eval run` is refused there too.

`cli/src/containment.rs` and the forge's and the version control's own files hold the list. In both modes your own allow rules for shell commands do not count while the classifier reviews; your deny rules do. Auto mode needs a model that has it (Opus 4.6, Sonnet 4.6 or Haiku 5.5, or later) and Claude Code 2.1.259 or later. Without it Claude Code starts the session in manual mode, where your allow rules do count, so `ns` reads the mode the session starts in, ends the session there if it is another one, and says why. It ends a session that shows both signs of Claude Code's bare mode the same way: no tools but `Bash`, `Edit` and `Read`, and no auto memory. With one sign only it warns and goes on. Every session would start the same way, so the unit is left as it was, with no attempt spent, and a night stops there.

This lowers the risk and is not a wall:

- The session runs on your machine as you. No sandbox limits what a command that is let through, or a program it starts, can read, write or reach on the network. A build script or a test of a poisoned dependency has your files and your login.
- A rule matches a command as it is usually written. Another way to write it is left to the classifier, which can be wrong.
- A session can take `NS_SESSION` out of the environment of a command, or write the state of `ns` from a script. Then only the rules and the classifier stand between it and the commands that lead to a merge, and only the classifier between it and the commands no rule names, such as `ns unit release`. An approval lets `ns` merge a held change when it runs with `--merge`. Where that matters, protect the branch on the forge so that a merge needs a review by an account the session cannot use.
- In a session that only reads there is no classifier when the model has no auto mode or your settings turn `useAutoModeDuringPlan` off. Your allow rules for shell commands count there again, next to the rules above, and `ns` cannot tell, because the session still says it is in plan mode.
- A session can edit `.nightshift/nightshift.toml` in the main checkout, and with it the version of `ns` the repository is pinned to. This version reads what a person must merge from the base branch on the remote, but one from before `CODEOWNERS` was read takes it from that same file, so it can merge a change this one leaves for a person. No rule refuses the edit, because a rule on the file would also stop work that has to change it. Look at `git diff` there before you start a night if you doubt it.
- Variables in the environment `ns` runs with, tokens included, are the session's too, and so are the MCP servers and connectors of your Claude Code.
- `.nightshift/check` runs as `ns` itself does, outside any session's rules, and so does a session your own supervising session runs from an offer, which has that session's permissions.

To put a wall around it, run `ns` itself in a container or a virtual machine that holds only the credentials it needs.

## Notify

`ns` can run a command of yours when a unit needs you, so you need not watch. It is a setting of the machine, in `~/.config/nightshift/config.toml`, and a repository's `.nightshift/nightshift.toml` cannot set it, so a repository cannot make your machine run a command. Edit the file by hand; `ns forge set` does not write it.

```toml
[notify]
command = "notify-send \"$NS_NOTIFY_MOVE: $NS_NOTIFY_TITLE\""
on = ["stuck", "waiting_for_human", "merged", "night_ended"]
```

`command` is a command line the shell runs. `on` lists the moves to run it for, and without it the four above are; `stopped` and `not_merged` are run only when `on` names them. A value of the wrong type, or a move not in this list, is an error, and `ns unit run` and `ns runner start` stop before they do anything.

- `stuck`: a unit got stuck, so a person looks first.
- `waiting_for_human`: a unit waits for a person, at a gate or with a change request to merge.
- `merged`: a unit's change request merged.
- `night_ended`: `ns runner start` finished writing its summary, whether by hand or from the runner. A dry run tells nothing.
- `stopped`: a unit's run ended without moving it, for a usage limit, a harness that does not start sessions as `ns` asks, `ns unit stop` or the runner's stop. The unit sits in its state with no run, and `ns unit run` resumes it. The reason says which.
- `not_merged`: `ship` did not merge the change request, because the change touches a path that has an owner in `CODEOWNERS`, the risk classifier held it, or the unit's recorded base was refused or could not be checked. The reason is why.

The command gets the move and its facts in its environment, and never on its command line, so the text of a unit cannot become part of it: `NS_NOTIFY_MOVE`, `NS_NOTIFY_UNIT`, `NS_NOTIFY_TITLE`, `NS_NOTIFY_STATE`, `NS_NOTIFY_REASON` and `NS_NOTIFY_URL` (the change request's address, or the unit's before it has one). For `merged`, the reason is empty unless something only the merge could show failed or is left for you to check. `night_ended` has `NS_NOTIFY_SUMMARY`, the path of the summary file, and no unit. Its input and output are discarded.

A command that fails, is missing, or runs more than 30 seconds, when it is killed, never changes what happens to the unit or the night: `ns` writes `{"notify":"failed","reason":..}` to the run log and goes on. A move notifies once for a unit, so resuming it does not tell you again what you were already told; a move it has not made yet still does. With no `[notify]`, nothing runs. `ns doctor` checks that the command's program exists.

A session or script that supervises `ns` runs `ns unit wait` instead: it blocks until a unit gets stuck, waits for a person, merges, is stopped, is left unmerged or waits for a unit that merges next, or the night ends, in any `ns unit run` or `ns runner start` of the repository, and prints that move as one JSON line with the same facts. It works with no `[notify]`. `ns unit wait --help` lists its flags. It also exits on an `offer`, a session that `ns unit run --supervised` waits for a supervisor to run with `ns session start` and `ns session end`; no `[notify]` command is run for it, nor for `waits_for_unit`.

## Credits

Adapted from [mattpocock/skills](https://github.com/mattpocock/skills), [cursor/plugins pstack](https://github.com/cursor/plugins/tree/main/pstack) and [addyosmani/agent-skills](https://github.com/addyosmani/agent-skills). See [`NOTICE.md`](NOTICE.md).
