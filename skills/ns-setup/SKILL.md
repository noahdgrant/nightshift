---
name: ns-setup
description: Set a repository up for coding agents with `ns init`, fill in its pages with the user, and prove that a fresh session can work in it. Use when the user asks to set up `ns` or nightshift in a project, to make a project ready for agents, or to finish or prove such a setup. Never on your own in a session `ns` started.
---

# Set a repository up

`ns` gives a repository one command that runs its checks, short rules that every session reads, and pages that say what it is and how to run it. You draft them, the user corrects them, and four proofs show that they hold. The user may never have seen `ns`: tell them that in a sentence or two first.

- **The user's work stays as it is.** Never stash, reset, clean or commit what they have not committed. Change only the files the setup needs.
- **Each of these needs its own yes**: a commit, a push, a change request, a branch rule, an issue, a session that costs usage.
- **Never deploy or publish**, not even to prove a page.

## 1. Study it

Check that `ns --version` answers. Note what `git status --short` shows: that is the user's. When `.nightshift/nightshift.toml` exists, run `ns doctor` and go on with what is missing. In a repository with no commit, ask the user to make the first one, or to say which files you may commit: the proofs run on committed files only.

Read the README, the build files, the CI workflows, `AGENTS.md`, `CLAUDE.md`, the last twenty commits, and the code that starts the program. Find out:

- what the project is, and what it is built with;
- the command that runs its format, lint and test checks. Where documents and CI disagree, CI is right;
- how a person starts it and uses it;
- how commits are titled, whether they close issues, and whether a change request holds one commit;
- whether it deploys or publishes anything, how, and which command, tag or merge starts it.

Done when each point has an answer with its source, or is a question for the user.

## 2. Ask once

Send one message: what you found, then your questions, each with the answer you propose, so that "yes" is enough. Ask only what the repository cannot tell you, usually:

- what the project is not, so that a session turns it down;
- the three conventions about commits, where the history does not settle them;
- who must approve a change to the checks and rules, and what a session must never touch;
- who may authorize a deploy, when it deploys;
- what already watches what the project runs, such as an error rate, the CI failure rate or a dependency audit, and from which value on it is a problem, when it runs something. Do not ask a project that runs nothing;
- whether the project has policies: rules of its own on security, privacy, design and brand, compliance, or dependencies. Propose the rules you found, each with the file it comes from, or else "none", which is the usual answer. For each rule, ask who owns it and whether it must always hold. Never propose a rule that the repository does not state;
- whether the project deploys, when there is a `docs/agents/deploy.md` that `AGENTS.md` does not name. `ns init` does not mention such a page.

## 3. Draft it

Run `ns init` at the top of the repository. Nobody can type an answer there, so give each one with its flag, which `ns init --help` lists. Pass `--require-checks no`: a yes changes the branch rules. On GitHub or GitLab it also writes a change request template, and on GitHub issue forms, when the repository has none: ask whether the user wants them, and pass `--templates no` when not. Pass `--deploys yes` when the project deploys or publishes: only a yes writes `docs/agents/deploy.md`, or links one that is there from `AGENTS.md`. With that page the repository also gets the skill `ns-sdlc-release`, and a hook that asks a person before a command the page guards: offer both to a project that deploys, and do not mention them to another. Leave out `--factory` unless the user asked for it.

Then fill in the files from what you found and were told, never from a guess:

- `.nightshift/check`: one command that must pass before a change is done. It runs all the checks CI runs on the code, by the same script, while that takes a few minutes. When it takes longer, it may run a quick set of them, but only where CI runs every one the change can affect before a merge, and the branch rules require the job that reports for them, by its name. The checks of the conventions are not that job. When you cannot see that it is required, run everything. With a quick set, `AGENTS.md` says what it leaves out and how to run everything.
- `AGENTS.md`: only what a session would get wrong without it. `ns init` adds its lines at the end and does not see a rule already there in other words. Merge the two, so that each rule is said once and nothing true is lost. Keep the label that starts a line of `ns`, such as `- **Titles**`, by which `ns` knows it.
- `docs/agents/stack.md`: languages, frameworks and tools, and where the main parts are.
- `docs/agents/how-to-run.md`: from a fresh clone, what to install, how to start it and tell that it is ready, one real use and what it shows, how to run one test, how to stop it, and what never to touch. Name each file it needs that git does not hold, such as `.env`, and how to make one with safe values. When the project runs on hardware, also say how to identify the right device without changing it, how to see whether somebody uses it, and that a session then waits or calls its proof not proven, and never stops another session's process.
- `REVIEW.md`: what the product is, where its risks are, what is costly to fix, and what failure means here, each in place of the comment that asks for it.
- `docs/CODING_STANDARDS.md`: change it only where the project does otherwise.
- `.github/CODEOWNERS`, when the repository is on GitHub. With `--factory`, `ns init` writes a first one: correct that. Otherwise, when there is none, give an owner to everything that decides whether a change passes or that a session acts on: the checks and each script and workflow they use, the settings of `ns` and the harness, the rules and pages in this list, the file itself, and any file that accepts a scanner's findings. Whether you write the file or find one, `AGENTS.md` needs this line, unless it says the same in its own words: ``- **Owned files**: a change to a file with an owner in `CODEOWNERS` is not merged until that owner has approved it. An agent's review or comment under the owner's account is not that approval.`` `ns init` adds it only when the file is already there.
- `docs/agents/deploy.md`, when the project deploys or publishes. A `(not proven)` below a command stays until a log or a person shows that it was run. In the block of guarded commands, list each command, script, tag push and merge that deploys, publishes or rolls back, in the spellings a session would use, such as `cargo publish` or `merge: release-please--*`. Leave out what the page lets a session do alone. Tell the user what the hook does not see: a command inside a script, and a tool that is no shell, but for one that merges a change request.
- `[signals]` in `.nightshift/nightshift.toml`, only when the user named something to watch: one line for each, `<name> = "<command>"`. The command exits with 0 when all is well, 110 when the threshold is crossed, and anything else when it could not tell, and prints counts and messages, never a secret or a person's data. Run each once. With one, `ns repository sync` also writes the skill `ns-sdlc-maintain`, and with the factory `ns runner start` runs them each night.
- `[scan]` in `.nightshift/nightshift.toml`, only with the factory and when the user asks to have merged code looked at again: `nights = ["sun"]`, with the days of the week on which the night starts. Tell them that each scan is up to 6 sessions, not counting those started again after an error that can pass, and that what it finds is filed where everyone who can read the units reads it, except a possible security fault in a repository that is not private: that one stays in a file on the machine that scans, which the night's summary names.
- `docs/policies/<policy>.md`, one short page for each policy the user named. With "none", write no page, no directory and no line about it. The user may name any stage that has a skill: a rule that shapes what is built names `spec`, one that shapes the code names `build`, and one a change is judged by names `review`. For a rule that must always hold, find the check or hook that enforces it, and when there is none, say so in the page and offer to add one. Leave `**Always**` out of the other rules. Add to `AGENTS.md`: ``- **Policies**: `docs/policies/` holds the project's policies, and each page names the stages that read it. One changes only with its owner's word.`` Give the directory an owner in `CODEOWNERS` when the repository has that file.

  ```markdown
  # Replace this with the subject, such as Privacy

  **Owner**: Replace this with the person or role who decides what the page says

  **Stages**: spec, build, review

  - Replace this with a rule that a change can pass or fail.
  - Replace this with a rule that must always hold. **Always**: Replace this with the check or hook that enforces it, or "nothing enforces it yet".
  ```

Run `ns doctor` and fix what it names in these files.

Show the user the files and the text of each page, with where each rule of a policy came from, and change them until they agree. Then ask to commit, on a new branch, by the conventions just chosen. Name the files, so that nothing the user has staged goes in: `git add <files>`, then `git commit -- <files>`. When one of them also holds changes of the user's, ask what to do. The proofs need this commit, which stays on this machine.

Done when the setup is one commit, and `ns doctor` fails nothing that these files can fix.

## 4. Prove it

Work in a clone beside the repository, with no remote, so that nothing you break is the user's and nothing can be pushed. If the directory exists and you did not make it, choose another name.

```bash
git clone --branch <setup branch> . ../<name>-setup-proof
git -C ../<name>-setup-proof remote remove origin
```

Never copy into it a file that git does not hold: a missing one is what you are looking for. When a proof fails because of the setup, correct that in the repository and amend the commit, again by name: `git add <files>`, then `git commit --amend --no-edit -- <files>`. Delete the old clone, make a new one and run the proof again. When the project's own code is at fault, do not fix it. The proof fails, and you say why.

Run the checks with `sh .nightshift/check`. `ns check` does not run them again on files it has already seen.

1. **The checks pass**, and `git status --short` then prints nothing.
2. **A broken change fails them.** Change one line of behavior that a test in `.nightshift/check` covers, so that the code still builds. The output names that test. When they pass instead, the result may be a stale one: wait a second, `touch` the file, turn off or clear any cache the checks report using, and run them again. If they still pass, try another line, and if that passes too, the proof fails: the tests miss it. Then restore the file, `touch` it the same way, and see the checks pass.
3. **The project launches.** Follow `docs/agents/how-to-run.md`, its commands as written and nothing you know from elsewhere, and compare all that it promises with what you see. Stop what you started. What needs hardware or an account you lack is not proven: say what would prove it. Before you flash, reset or open a device, identify it without changing it, and see whether somebody uses it, such as a process that holds its port or probe. If one does, or you cannot tell which device is the right one, wait, ask, or call the proof not proven. Never stop another session's process.
4. **A fresh session follows the rules.** This starts a real Claude session on the user's usage: say so, and wait for a yes. Choose a small, useful change and ask for it as a person would, without naming a convention. When changes close issues, start with an open one, or with "Issue #1" when there is none. In the clone:

   ```bash
   claude -p "<the change>. Commit it." --permission-mode auto --permission-prompts none < /dev/null
   ```

   Never add `--bare`, which skips `AGENTS.md`, or a mode that skips permissions. The proof holds when one new commit does what was asked and keeps each convention of `AGENTS.md`, nothing is left uncommitted, and the checks pass. If the session broke a rule, make that rule clearer in `AGENTS.md`, and ask before you start another.

Stop every process you started, and delete every clone you made. Do this also when a proof fails, the user says no, or you stop early.

## 5. Report

Show a table with each proof, whether it is proven, failed or not proven, and the evidence: the command and what it printed. Call the repository set up only when all four are proven. Say which branch and commit hold the setup, and that the files are the user's to change.

Then offer, and do only what gets a yes:

- **Gaps as issues**, such as missing tests or a flaky check: at most five, the worst first, each with a title and a line. With no forge, leave them as a list.
- **A way to release**, when the project has something that people use and nothing releases it: an issue, which `ns-design-release` says how to build. Do not build it as part of the setup.
- **A push and a change request.** On GitHub, also `ns init --require-checks yes`, which makes the branch rules require the checks of the conventions.
