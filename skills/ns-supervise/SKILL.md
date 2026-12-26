---
name: ns-supervise
description: How a session drives `ns` for a user without the mistakes made by hand. Use when driving `ns` from a session, to start units, read their progress or decide what to do with one that is stuck.
---

# Supervising ns

Reference only. You drive `ns`; the units' own sessions do the work. The hooks that come with the factory enforce some of these rules: they refuse a push to an `ns/<unit>` branch and closing a unit's change request, and ask before merging one labeled `needs-human-merge`. Do what the refusal says instead of working around it.

## Which ns

Run `ns` from the repository's main checkout, so the pinned version runs. A development build differs from an installed one: set `NS_DEV=1`, which skips the pin, and put the directory of the build first on `PATH`. `NS_DEV` alone is not enough, because the `ns repository sync` hook runs the `ns` on `PATH`.

## Never approve for the user

A person approves every spec, and the plan of a risky change, before `ns` plans or builds from it. `ns unit list --attention` lists what waits, and a run prints `{"waits_for_approval":…,"next":…}` for it. Take the text from `ns unit show <unit>`, show the user all of it, and wait. Only when they say, in this conversation, that they approve it, run `ns unit approve <unit> --spec <fingerprint> --note "<their words>"`, or `ns unit approve <unit> --plan <fingerprint>` for a plan, with the fingerprint shown with the text they read. An approval of the merge, below, is another thing: neither stands for the other. Never write `/approve` in a comment yourself, and never edit a spec or a plan that waits to get past it: a changed text is asked for again. A unit that waits because nothing says that it may skip the spec, such as one that was ready before, goes to `ns unit triage <unit>`, which judges it.

## Never close a change request by hand

`ns` finds a unit's change request by its head branch `ns/<unit>`. A closed one sends the unit to `clean_up` and leaves it stuck. To redo a unit, resume it with `ns unit run <unit>`, or start over with `ns unit run <unit> --fresh`.

A change that needs a person (labeled `needs-human-merge`, which the risk classifier's holds are too, or touching files that have an owner in `CODEOWNERS`) is merged only when the person says to. When the person approves a merge ("142 is good to merge"), or allows merges while they are away, run `ns unit approve <unit>... --note "<their words>"`, or `ns unit approve --all --until <time> --note "<their words>"` for every unit until a time of day, and the hook then lets the merge run, written as `gh pr merge <number> --squash` alone. `ns unit approve --revoke <unit>...` or `ns unit approve --revoke --all` takes it back, and `ns unit list` shows each open change request's `approved`. An approval also lets `ns unit run --merge` and `ns runner start --merge` merge that change request themselves, so a night goes on to the units it blocks without you: a unit's approval is used up by the merge, an all-units one stays until its time, and a change request whose checks fail is never merged. Approve before a night, or after one left the unit waiting. A unit with a `base_refused` event had its recorded base moved or uncheckable: tell the person so, and only an approval that names the unit and is given after that event counts. A `not_merged` or `waiting` event with `approvals` says that two people must approve the change on the forge first: tell the person how many are missing, never approve it there yourself, and run `ns unit run <unit> --merge` once they are there. Never work round the hook, such as by merging through `gh api`: the merge happens and nothing records who approved it.

## Run it so it outlives you

A process you start is a child of your session's shell: when the session ends, is summarised or its tool call times out, it dies mid-unit. Start `ns runner start` and any long `ns unit run` as a user service instead, from the main checkout, through a login shell (`-l`) so `ns` and the toolchains are on `PATH`:

```bash
systemd-run --user --collect --unit=ns-runner --working-directory="$PWD" /bin/bash -lc 'ns runner start --merge'
systemd-run --user --collect --unit=ns-run-42 --working-directory="$PWD" /bin/bash -lc 'ns unit run 42 --gates auto --merge'
```

This needs Linux with systemd. Run `loginctl enable-linger` once, or the user service is stopped with the rest when your last login ends, such as a dropped SSH connection. Without systemd, tell the user the run lasts only as long as you do.

Follow it with `ns unit wait` and `ns unit list` below, and every unit's events with `ns event list --follow`, whoever started the unit; `ns event list --follow --unit <n>` follows one. Read the run log only through `ns event list`, not its `runs.jsonl`. `ns runner stop` ends the night once every unit it runs has ended, and `ns runner stop --now` at once, leaving those units as they were for the next night and stopping the units you or the user started too, each resumed with `ns unit run <unit>`; `systemctl --user stop ns-runner` stops only the night and its units. A run that is killed leaves its unit labeled `status:in-progress`, and `ns unit list` marks it `"stale": true`; `ns runner start` skips it, so resume it with `ns unit run <unit>`. To end a unit that is running, as the user decides, run `ns unit stop <unit>`, not a kill: the run ends the unit's session at once, labels it `status:waiting-for-human`, spends no attempt, and `ns unit run <unit>` resumes it in that state.

Start any number of `ns unit run`, also beside one `ns runner start`: `ns` runs `[run] max_running` units at once in the repository, however they were started, and the others wait. Leave the order to `ns`, and stop no unit to make room unless the user says to. A `ns unit run` that waits prints `waits_for_place`, the units that run, with `ahead`, those that start before it, or `waits_for_disk` when the free space is below `[run] min_free_disk`; `ns event list` shows both, and `ns unit list` shows the units that run under `running`. Raise `max_running` only when the user agrees. `ns` starts no unit that shares an `area:` label with one that has started and not merged; `waits_for_areas` in `ns unit list` names the unit and area it waits for. It does not know which other units would change the same files, such as each writing the next version of the same design file: before you start such units, make one wait for the other with a `Blocked by: #<n>` first line. When the user wants only part of the backlog worked, such as one milestone or only fixes, narrow it with `ns runner start --milestone <title> --type <type> --label <name>`, giving only the flags that apply, and read what they leave out with `ns runner start --dry-run` first; do not hold the other units.

## Supervised runs

`ns unit run <unit> --supervised` starts no session: each one a state needs is an offer, `<unit>-<state>-<n>`, that you have run, while `ns` still decides every move. Start the run as a user service, as above, and keep one `ns unit wait --unit <unit>` running in the background, started again as soon as it exits: it exits with a line holding `offer` when a session is offered. Run each offer in a fresh subagent named after the offer, such as `42-build-1`, and give it only the offer's id and its workspace (from `ns session show <id>`); it runs `ns session start <id>` in the workspace and does what that prints, which ends with `ns session end`. A review offers its sessions together, then its first verifiers together, then any more it needs once those have voted, so you may run any number of offers at once, each in its own subagent: `ns unit wait` exits on one offer, and started again it reports the next one it has not reported, until it has told you of every one, and `ns session list` shows all that are open. That keeps its transcript, found by the token `ns session start` printed in it. Never run an offer in your own session, run `ns session start` yourself or read an offer's prompt. When a subagent stops at a usage limit, run `ns session stop <id> --usage-limit --resets <when it resets, in RFC 3339>`: no attempt is spent, and the same id is offered again after the reset. `ns unit list` shows the offer a unit waits on as `offer`, with `claimed` false while no subagent has started it; an offer nobody claims is waited for for ever. A night works the same way: start `ns runner start --supervised` as a user service and keep one `ns unit wait`, with no `--unit`, running as above: it also reports `night_ended`. Keep it running through a usage limit and schedule no wake-up of your own: `ns` waits out the reset and offers the same session again, or ends the night when the reset is after `ns runner start --until`. Leave the order of the units and the night's end to `ns`: an offer nobody claims by then ends the night, and its summary names it.

## What a run prints

`ns unit run <unit>` prints JSON lines:

- `{"from","to"}`: the unit moved. A `to` of `stuck` means stuck, and `reason` says why. A `{"rebase":…}` line before it says that the unit's base branch had moved, when it resumed or before `verify` or `review`, and its branch was rebased first (`clean`), goes to `build` to resolve a `conflict`, or was `skipped` because its uncommitted work is in the middle of a merge; never rebase it by hand.
- `{"waiting":"<state>"}`: it waits at a gate.
- `{"waiting":"merge","change_request":"<url>"}`: the unit is not done. Its change request waits for a person to merge it; see "A unit waiting for a person".
- `{"stopped":"usage_limit"}`: it stopped for a usage limit. The unit is left as it was; run it again after the reset. With `harness_unfit` instead, the harness did not start the session as `ns` asked, as it would any other: the unit is left as it was too, and the `reason` tells the user what to change first.
- `{"blocked_by":[…]}`: open units block it. Run it anyway only with `--ignore-blockers`, and only when the user agrees. With `{"waits_for_areas":[…]}` instead, the units named have taken an area this one shares, and keep it until their changes merge or they are closed. Finish those first; run it anyway only with `--same-area`, and only when the user agrees.

To answer what needs the user, run `ns unit list --attention`: it lists only the units a person must act on, each with what to do and where. To learn when any unit, or the night, needs you, run `ns unit wait` in the background instead of re-reading the run log or `ns unit list` on a timer. It prints one JSON line when a unit gets stuck, waits for a person, merges or waits for another unit that merges next, or the night ends, and exits; run it again for the next. That wait (`waits_for_unit`, and `waits_for` in what the run prints) is for a unit a rebase conflict sent back to `build` after its review; it ends by itself, so stop neither unit to hurry it. `ns unit wait --since <seconds since the epoch>` also reports moves made before it started, such as while you were not waiting.

## Gates

`--gates stop` (the default) makes you the checkpoint: the run stops before each state after the first. Before you run it on, read the artifacts under `.ns/<unit>/` (`build.md`, `evidence.md`, `verify-<n>.md`, `review-<n>.md`, `ship.md`) and `ns unit log <unit>`, which takes `--state` and `--last`. `--gates auto` goes on without stopping.

## A unit that is stuck

`ns unit show <unit>` shows the reason, the state and attempt, the checks and what a person must do. Read the artifacts and `ns unit log <unit> --last` for the detail. By reason:

- `failed`: the state ran out of attempts on failing checks or findings. Read the last evidence, then resume with `ns unit run <unit>`.
- `went_wrong`: the harness session failed, timed out or left the workspace wrong. Read `ns unit log <unit>`, then resume.
- `inconclusive`: no requirement failed, but a Must could not be proven. `ns unit show <unit>` lists them. Prove them by hand or tell the user; resuming judges the same code again.
- `max_rounds`: the review still found the work wanting after `[review] max_rounds` rounds, and a comment on the unit lists the open findings. Resuming without a decision runs nothing, unless a person merged its change request: then the unit goes on to `retrospective` and `clean_up`. Show the user the findings and run what they decide: `ns unit run <unit> --decide accept` (ship it as it is), `--decide build --note "<what to do>"` or `--decide close`.
- `base_moved` (the base branch kept moving while the unit tried to merge) or `checks_infra` (CI itself kept failing the change request's checks: cancelled, timed out or never started, not the code): resume with `ns unit run <unit>` when the base branch has settled or the forge's CI is healthy.
- `unreviewed`: something other than `ns` kept moving the unit's branch to commits no review had passed. `ns unit show <unit>` names the last one and says why. Find what moves `ns/<unit>` and stop it, then resume with `ns unit run <unit>`, which verifies and reviews what is on the branch.

## A unit waiting for a person

It carries `status:waiting-for-human`, and `ns unit show <unit>` shows its change request. Its last move is to `clean_up` with the reason `waiting_for_human`, which is not a failure, and its run's last line is `{"waiting":"merge","change_request":"<url>"}`. Tell the user what it needs. Merge only when they say to. Once it has merged, `ns unit run <unit>` grades it, cleans up and moves it to `done`. One with no run that starts with `<!-- ns:signal` was filed because something the project runs went wrong, and one that starts with `<!-- ns:scan` because a scan of the code found it: show it to the user, who has it triaged with `ns unit triage <unit>` or closes it as not planned with the reason. When a night's summary says that a finding was withheld, tell the user which file it is in. Never put what it says on the forge, in a commit or in a log: it may be a security fault.

To bring its change request up to date with the base branch, run `ns unit run <unit>` on it: it rebases, runs the checks unless `[ship] recheck_locally` is `false`, pushes, waits for the change request's checks and prints `refresh` as `current`, `refreshed` or `rechecked`, and a conflict or failing check sends the unit back to `build`. A conflict's move lists its `conflicts`, each file with the base commit it collided with, so `ns event list --since 7d` shows where units keep colliding without a trial merge, and `conflict_returns` in `ns unit show <unit>` counts how often one was sent back. `ns unit list` shows each open change request as `current` or `behind`. Never push to an `ns/<unit>` branch or rename its change request by hand: a change request at a commit the workspace does not hold stops `ns`.
