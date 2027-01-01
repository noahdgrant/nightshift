# What `ns` does with a unit

For a person who runs `ns`: where a unit is, why it waits or is stuck, what merges without you, and how to stop it. `ns <noun> <verb> --help` has the flags, the comments in `.nightshift/nightshift.toml` the settings, and [EVENTS.md](EVENTS.md) the JSON.

## See where a unit is

- `ns unit list --attention` lists only what needs you, with what to do.
- `ns unit show <unit>` says why a unit is stuck or waits, with the text of its spec and its plan. `ns unit log <unit>` shows what its sessions did.
- The unit's one `status:` label says it on the forge. `ns` sets it, so do not change it by hand.

| Label | Meaning | What you do |
|---|---|---|
| `status:needs-triage` | Nobody has looked at it. | Nothing: a night triages it, or `ns unit triage <unit>` now. |
| `status:needs-info` | It waits for the answer to a question on it. No night looks at it again. | Answer in a comment, then `ns unit triage <unit>`. What someone outside the team answers counts once you say it in a comment of your own. |
| `status:needs-repro` | A bug that nobody can reproduce yet. | Nothing: a night looks for a reproduction, or `ns unit troubleshoot <unit>` now. |
| `status:needs-define` | It needs a spec, or its spec needs an approval or a plan. | `ns unit define <unit>`, approve the spec, or `ns unit plan <unit>`. |
| `status:ready-for-agent` | It can be built, unless its spec or its plan waits for your approval. | Nothing, or approve it. |
| `status:wait` | You held it with `ns unit hold`. A night leaves it alone. | `ns unit release <unit>`. |
| `status:in-progress` | `ns` runs it. When `ns unit list` marks it `stale`, its run was killed. | Nothing. A stale one: what `--attention` says. |
| `status:waiting-for-human` | You have to act, and nothing is broken: a merge, an approval, a gate, a unit you stopped, a problem a signal or a scan filed, or work that needs hardware, credentials or a decision. | What `--attention` says. |
| `status:stuck` | `ns` gave up. A night never resumes it. | See [Why a unit is stuck](#why-a-unit-is-stuck). |
| `status:split` | Its child units carry the work. | Close it when they are done. |
| `status:wontfix` | Triage or a person decided against it. | Nothing. |

## The states of a run

`ns unit run` takes a unit through these. By default it stops before each one after the first, so that you can look; `--gates auto` goes on.

| State | What happens |
|---|---|
| `setup` | The unit gets a workspace, `<repository>.workspaces/<unit>`, on the branch `ns/<unit>`, which starts from the base branch's newest commit. |
| `build` | A session writes the change as one commit. Then `ns` runs the checks. |
| `review` | Sessions prove each requirement and look for what is wrong. What they find, or a requirement that is not met, sends the unit back to `build`. |
| `ship` | `ns` rebases the branch, runs the checks again, opens the change request and waits for its checks. It merges, or leaves that to you. |
| `retrospective` | Once the change has merged, a session grades how the unit went. |
| `clean_up` | The workspace and the branch are deleted, and the main checkout is brought up to date. A workspace that holds work the merged change lacks is kept, and the unit is stuck. |

A state that fails is tried again, up to `[run] max_attempts` times. Findings and rebase conflicts send the unit back without spending an attempt; findings have a limit of their own, `[review] max_rounds`. `cli/src/state.rs` has every transition.

## What you approve

**Before it is built.** A person approves every spec, and the plan of a risky change: one that touches a path with an owner in `CODEOWNERS`, that the risk classifier holds, or whose files `ns` cannot tell.

| The unit has | It is built once |
|---|---|
| a spec and no plan | you approved the spec |
| a spec and a plan | you approved the spec, and you approved the plan or `ns` cleared it |
| a plan and no spec | `ns` cleared the plan |
| neither | `ns` cleared the description as it stands |
| a plan that cuts it into child units | never: approve the cut in a session with `ns-sdlc-plan`, which files them |

Read the text with `ns unit show <unit>` and run the `ns unit approve` command it gives. Or comment `/approve spec` or `/approve plan` on the unit, on the first line. An approval is for the text as it is: a changed spec or plan waits again, also in the middle of a run. To take one back, delete its comment.

When your sessions use your account on the forge, nothing on the unit tells your approval from one that a session posted. In a session you drive, a hook asks you before it posts one, and it knows a command by its text alone. In a session `ns` starts, rules and the harness's classifier refuse it. Neither is a barrier.

**Before it merges.** See the next section. The two are apart: an approval of a spec merges nothing.

## What merges without you

Without `--merge`, nothing: the change request waits for you. The nights of `ns runner install` run without it. Such a run puts no `needs-human-merge` on a change that a person has to merge, and does not ask the risk classifier, so `needs` in `ns unit show <unit>` lacks its answer.

A hook asks you before a session you drive merges a change request that a person has to merge, with the label or without it, and also when it cannot tell, such as for a unit whose run log is on another machine or, with `[merge] risk = "hold"`, one the classifier gave no answer on. It judges a change request `ns` did not make by its paths and its label alone, and there a missing `CODEOWNERS` holds nothing. `ns unit approve` answers it for a unit beforehand, but not where two people must approve or the deploy page guards the merge. A deploy page it cannot read, as `ns doctor` tells, has it ask before every merge in the repository.

For change requests `ns` did not make, `ns unit approve --all --until 06:30 --other-changes` answers it for the night, beside the units, and `ns unit approve --change-request 34` for one, at the commit and the base branch it has now. The first covers a release's change request too, unless the deploy page guards its merge. Neither covers a branch of a fork, a merge that the deploy page guards or one that two people must approve: `--change-request` then records nothing and says why. The merge must name the commit it merges, with `--match-head-commit` or a tool's `expectedHeadSha` beside its `repository`, and an unfinished or failed check still refuses it. With `[check] before_merge = false` nothing looks at the checks, so neither answers and you are asked. Take the first back with `--revoke --all`, and the second with `--revoke --change-request 34`, and `--repository` where it was given with one. The hook asks you when a session gives one. `ns event list` shows each merge it let through as `merge_approved`, with the change request and its commit. Where a repository has the framework alone, these approvals, those in the chat and both ways to take one back work the same, but `before_merge = false` there leaves only the questions of the deploy page. Every form that names a unit or covers units alone needs the factory, and so does `ns event list`.

You can also approve in the chat of a session you drive: the whole message `approve 34` gives what `ns unit approve --change-request 34` gives, and `approve all until 06:30` what `ns unit approve --all --until 06:30 --other-changes` gives. `approve iof 34`, or `approve owner/iof 34` where the owner is another, is for a change request of another repository, and gives what `ns unit approve --change-request 34 --repository iof` gives. The session's own repository keeps it and its settings judge it, but the `CODEOWNERS`, `[merge] two_approvals` and deploy page that count are those on the base branch of the change request. When they cannot be read, nothing is approved. The merge must then name the repository, with `--repo` or a tool's `repository`, and a command must hold nothing else and no quotes: a `cd` into a checkout of it does not count. A hook records it in the repository the session is in, and says what it recorded or why it recorded nothing. The commit is the one the change request has when the session takes the message up, which for a message sent while it works can be later than when you wrote it: read the commit in the answer. An `until` more than 18 hours ahead records nothing, for then its time has probably passed while the message waited. No harness says who wrote a message, so another hook refuses a session any tool call with such a text as one of its inputs. Both hooks must be installed, which `[check] before_finish = false`, or `before_merge = false` with `[supervise] hooks = false`, prevents. With `before_merge = false` a message records nothing, except that with the factory `approve all until 06:30` still covers the units. In a session that `ns` started and in a subagent the message does nothing.

None of these covers a merge that the deploy page guards, such as a release's. For that the whole message is `approve release 34`, or `ns unit approve --change-request 34 --release` in a terminal. A repository turns it on in `docs/agents/deploy.md` with a block beside the guarded commands that names the branches:

````
```approvable
merge: release-please--*
```
````

The block that counts is the one on the base branch of the change request, when you approve and again at the merge. The approval covers that change request of this repository alone, at the commit and the base branch it has then, and answers for an owned path too. It lets a session make the merge without a question, also in a mode that skips questions, written as `gh pr merge 34 --squash --match-head-commit <commit>` with nothing beside it, or with a tool as above. It covers no other guarded command, no unit's change request, none of a fork and none that two people must approve, and `ns` itself still leaves the merge to you. `--revoke --change-request 34` takes it back. It is kept in a file on the machine, so a session with full access could write one itself: leave the block out where that is too much to risk. A repository called `release` is written with its owner, as in `approve owner/release 34`.

With `--merge`, `ns` merges a change request when all of this is true:

- It is at the commit the last review passed with every Must proven, or at a rebase of it that changes no file's content. Two exceptions are your word: findings you accepted with `--decide accept`, and a change request you opened yourself for a stuck unit, which no review reads.
- Every check on it passed. A repository that reports no check within `--ci-start-seconds` counts as one that has none.
- It touches no path that has an owner in `CODEOWNERS`, as the base branch has that file now. With no such file, or one `ns` cannot read, every change waits for you.
- It touches no path that `[merge] two_approvals` names.
- `docs/agents/deploy.md`, as the base branch has it now, does not guard the merge of its branch, as `merge: *` or `merge: ns/*` does. With no such page, or none of these lines in its guarded commands, nothing is held. With a page or a line of its guarded commands that `ns` cannot read, or a second block of them, every change waits for you.
- The risk classifier does not hold it. This counts only with `[merge] risk = "hold"`, as the base branch has that setting now. The default, `record`, writes the answer down and holds nothing. A value that `ns` cannot read holds every change.
- The commit the unit is recorded to start from is on the base branch. A session can move that record. It is also refused when the unit started from commits that are not on the base branch, as `ns workspace new <unit> --base <ref>` or an older `ns` can have it, until they are, and when the base branch was rewritten or is missing. The commits between the base branch and that start are in the change request too, so merging or approving the unit merges them as well. The reason says how many there are, where `ns` can tell.

The base branch is the default branch of the remote, as the remote names it at that moment. `ns` opens the change request into it. What the main checkout is on does not change which of these rules hold a change. Nor does it change where a new unit starts: from the base branch's newest commit, without what you have not pushed, and `ns` says so when there is any. When the remote does not answer, no new unit starts, and no `ns unit troubleshoot`. Only with no base branch on the remote does a unit start from the main checkout's commit. `ns` does work by the main checkout's `.nightshift/nightshift.toml`, except `[merge] two_approvals` and `[merge] risk`, and builds and reviews by its coding standards. When you point the change request at another branch, `ns` leaves the merge to you, approved or not, for it read the rules of the base branch.

Failed checks send the unit back to `build`, and a commit no review passed sends it back to `review`. For any other reason the change request gets the label `needs-human-merge`, and `ns unit show <unit>` lists the reasons under `needs`. Then you:

- **merge it yourself** on the forge. The next `ns unit run <unit>` or night grades the unit and cleans up.
- **let `ns` merge it**: `ns unit approve <unit>`, then `ns unit run <unit> --merge` or a night with `--merge`. `ns unit approve --all --until 06:30` covers every unit until then, and `--revoke` takes an approval back. Failed checks are never merged, approved or not. No approval lets `ns` make a merge that the deploy page guards: merge that one yourself. `ns unit approve` says so, and still records the approval for what else holds the unit. A path of `two_approvals` still needs two people's approvals on the forge, for that very commit. A unit whose recorded start was refused needs an approval that names it and was given after that.
- **bring it up to date**: `ns unit run <unit>` rebases it, runs the checks and merges nothing.

## A night

`ns runner start` runs the signals and the scan the repository asks for, triages what is new, looks for reproductions, and then runs the ready units, the highest priority first. `--dry-run` shows what it would do.

Merging aside, it does this by itself: it comments on units and labels them, closes one as not planned when triage says so, pushes `ns/<unit>` branches, opens change requests, files units for what a signal, a scan or a check after a merge finds, and deletes the workspaces and branches of merged units.

Without `--until` it ends when no unit is ready. With it, as in every night of `ns runner install`, it waits for more until that time, so a unit filed at 03:00 can be triaged and built. It ends earlier at `--max-units`, on a usage limit it cannot wait out, on a harness that is not fit to run, when several units in a row went wrong, or when you stop it. Units that run then finish, unless you stop them at once. The summary of the night says why it ended.

## Why a unit does not start, or waits

| It waits for | What ends it |
|---|---|
| you, because someone outside the team wrote it | Nothing: nights, triage and planning leave it alone. File it again yourself if you want it. |
| an approval | You approve it. When nothing says that it may go without a spec, `ns unit triage <unit>` judges that. |
| an open unit that blocks it | That unit closes, or you run it with `--ignore-blockers`. |
| an area: another unit with the same `area:` label has started | That unit's change merges or the unit is closed. A stuck or stopped one keeps its areas. Or run it with `--same-area`. |
| a place: `[run] max_running` units run already | One ends. |
| disk space: less is free than `[run] min_free_disk` | Space is freed. |
| another unit, in `ship` (`waits_for`) | That unit met a rebase conflict after its review, so it merges next. The wait ends when it merges, gets stuck, stops or is left to a person. Stop neither. |
| a usage limit | The run goes on after the reset. When that is after `--until`, or not known, it stops and leaves the unit as it was. |
| a supervisor, under `--supervised` | A supervisor claims the offer. |

A run also stops, with the unit as it was, when the harness starts a session in another way than `ns` asked (`harness_unfit`). The message says what to change.

## Why a unit is stuck

`ns unit show <unit>` gives the reason under `stopped`. `ns unit run <unit>` resumes it where it got stuck, with all its attempts again. One whose review failed goes back to `build`. `ns unit run <unit> --decide build --note "<what to do>"` sends one stuck in `build`, `review` or `ship` back to `build` with your word, and is the way on when you changed its workspace: a plain resume then refuses, and `--attention` and `ns unit show` give the command.

| Reason | What happened | What you do |
|---|---|---|
| `failed` | A requirement was not met, or the checks failed after the build, on every attempt. | Read `.ns/<unit>/evidence.md` in its workspace, then `--decide build --note`. |
| `went_wrong` in `build` | The checks never passed, or the session did not finish. | Read `.ns/<unit>/build.problem` in its workspace, or `ns unit log <unit> --last`, then resume. |
| `went_wrong` in `clean_up` | The change request was closed, or the workspace holds work that the merge lacks. The error names it. | Reopen the change request or move the work away, then resume. Or start over with `--fresh`. |
| `went_wrong` elsewhere | A session, the forge or the workspace let the state down each time. | Read `ns unit log <unit> --last`, then resume. |
| `inconclusive` | Two reviews in a row could not prove a Must from the workspace. A comment on the unit lists them. | Answer on the unit how each can be proven, then resume: the next review is shown it. |
| `max_rounds` | The last round of the review still had findings. A comment lists them. | Decide: `--decide accept` ships it as it is, but not with an unproven Must; `--decide build --note`; or `--decide close`. |
| `base_moved` | Other merges kept moving the base branch. | Resume when it is quieter. |
| `checks_infra` | CI itself failed the checks: cancelled, timed out or never started, also when run again. | Resume when CI works. |
| `unreviewed` | Something other than `ns` kept moving the branch to commits no review passed, or the unit has no build summary to review it by. | Find what moves it, then resume. |

## Stop, resume, start over, undo

| To | Run |
|---|---|
| stop one unit now | `ns unit stop <unit>`. Its workspace stays as it is, it loses no attempt, and `ns unit run <unit>` resumes it in that state. |
| end the night once its units have ended | `ns runner stop` |
| stop everything now | `ns runner stop --now`, with a night or without one. The night's units keep their label for the next night. Those started with `ns unit run` are stopped as above, and one that waits to start is left as it was. |
| have no more nights | `ns runner remove` |
| keep nights off a ready unit | `ns unit hold <unit>`. `ns unit run <unit>` still runs it. |
| start a unit over | `ns unit run <unit> --fresh`, which deletes its workspace and branch, whatever they hold |
| give a unit up | Close it on the forge. Its workspace and branch stay, and `ns workspace remove <unit>` removes the workspace. |
| clean up after change requests you merged | Nothing: the next night does it. `ns workspace prune` does it now. |
| undo a merged change | Revert it on the forge: `ns` undoes no merge. The change request says how under `## How to revert`. |

A run that is killed leaves its unit `status:in-progress`, and no night takes it. `ns unit list --attention` lists it with the command that goes on. That is `ns unit run <unit>`, unless it was killed in `review` or `ship` and its workspace holds changes that are not committed: a plain resume then refuses, for `ns` cannot tell your work from what the killed session left.

## When you work on a unit yourself

- **In its workspace**: edit it while the unit is stuck or stopped, do not commit, then `ns unit run <unit> --decide build --note "<what you did>"`. The build takes your work into its commit, and a review judges it. A plain resume does that only in `build`. In `review` and `ship` it runs nothing, and names that command. Do not edit it while the unit waits at a gate, for a review there may undo your work.
- **On its branch on the forge**: do not push there, and do not press "Update branch". `ns` overwrites no commit it did not make. It stops, and the error lists the commits, with the commands to keep or drop them.
- **With a change request of your own**: when a unit is stuck in `build`, `review` or `ship`, open one from `ns/<unit>` at the commit its workspace is at, and run the unit. `ns` takes it over and goes on at `ship`, with no review. One stuck with `max_rounds` needs `--decide` first.
- **Closing its change request** stops the unit, until you reopen it, and it goes on where it was, or you start over.

## How a change is judged

`review` works from what the unit asks: its description, its spec, its plan and the team's comments. Comments from outside the team reach no session. The notes are in the workspace, in `.ns/<unit>/`: `build.md`, `proof-<n>.md`, `scenario.md`, `review-<n>.md`.

- **The proof** has a verdict for each requirement, from running the change. A Must that cannot be proven here is `INCONCLUSIVE`. A Should or a Could then does not hold the change up. A later proof may carry forward what the last fix cannot affect, but no change merges on two such proofs in a row.
- **The scenario**: the session that writes the proof also runs one scenario on the code before the change and on the change. `ns` shows both sides in the change request, in place of the build's own evidence, with the commits they are from and at most 20 lines each. A change that is a feature, a fix or a faster way by the type of its title and shows the same on both sides fails the proof, and the unit goes back to `build`. A change with nothing to run, and one a person accepts whose proof is `INCONCLUSIVE` and has no scenario, shows the build's own evidence. What `ns` takes for a secret is removed, but it knows only the usual shapes of one.
- **`CHECK <name>`** leaves a requirement to a check on the change request: `ship` waits until that check has passed.
- **`AFTER MERGE`** leaves one to what only the merge can show. The change merges without it. Then a session looks, and says on the unit what it saw. One that fails becomes a new unit. One it cannot tell is looked at again on a few later nights and is then yours: `after_merge` in `ns unit show <unit>`.
- **A finding** sends the unit back only when most of the sessions that check it with evidence confirm it. Opinions count only when those are level. Later rounds read what changed since, so an old Important problem that the first round missed is not raised.
- **A unit cannot loosen its own review**: `REVIEW.md`, `docs/policies/` and `CODEOWNERS` are read from the base branch, and the coding standards from the main checkout. The checks run as the unit's branch has them, so `.nightshift/check` and what it calls need an owner in `CODEOWNERS`.

## What is no barrier

A session runs as you, with no sandbox. What it is refused, such as a push, a merge or `ns unit approve`, is matched on the text of the command and judged by the harness's classifier. `cli/src/containment.rs` has the list. The hook that asks before a session you drive merges knows a merge by the text of a command or the name of a tool too, so it misses one inside a script file or by `curl`. That stops mistakes, and not a session that sets out to get past it.

An approval in the chat is taken from whoever sent the message. A session in a repository without the hooks of `ns` can send it to a session in yours, and it counts when the harness, or what runs it, hands it over as bare text. So can a shell, which can hand the phrase to a new session of the harness, by a pipe such as `echo approve 34 | claude -p` or by a script: the hook does not see it there.

`ns` does guard against a session that moves the unit's branch or its recorded start: it takes both from the remote and the run log. All workspaces share one repository, though, and `ns` trusts these, which a session could change:

- `.git/ns/`, with the run log and the approvals of merges: it could approve its own merge, or name a commit as reviewed.
- `.ns/<unit>/`: it could forge a proof or a review that passed.
- The main checkout's `.nightshift/nightshift.toml` and coding standards: it could loosen how every unit is built and reviewed. `[merge] two_approvals` and `[merge] risk` count as the base branch has them.
- The shared git configuration, attributes and object files: it could send `ns` to another remote, or show a review another change than the one that merges.
- A change request it opens on the branch of a stuck unit: `ns` takes that for yours when you resume the unit.

Where that matters, have the forge hold the line, with branch rules that require the checks and a review, or run `ns` in a container or a virtual machine with only the credentials it needs.

## What is kept

In `.git/ns/` of the main checkout: the run log (`ns event list` reads it), the approvals of merges, a summary of each night (`night-<date>.md`), the transcripts of sessions for `[run] transcript_days`, and `grades.jsonl` and `findings.jsonl`, which `ns` never prunes. `findings.jsonl` and a scan's withheld findings can describe a security fault, so do not share them. On the remote, the branches `ns-screenshots/<unit>` stay, for the change requests show images from them, and `ns-eval-cases` proposes review cases, in a repository that has `evals/ns-sdlc-review`, for a person to merge.
