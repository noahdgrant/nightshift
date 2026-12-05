---
name: ns-supervise
description: How a session drives `ns` for a user without the mistakes made by hand. Use when driving `ns` from a session, to start units, read their progress or decide what to do with one that is stuck.
---

# Supervising ns

Reference only. You drive `ns`; the units' own sessions do the work.

The hooks `ns init` installs enforce some of these rules: they refuse a push to an `ns/<unit>` branch and closing a unit's change request, and ask before merging one labeled `needs-human-merge`. Do what the refusal says instead of working around it.

## Which ns

Run `ns` from the repository's main checkout, so the pinned version runs. A development build differs from an installed one: set `NS_DEV=1`, which skips the pin, and put the directory of the build first on `PATH`. `NS_DEV` alone is not enough, because the `ns sync` hook runs the `ns` on `PATH`.

## Never close a change request by hand

`ns` finds a unit's change request by its head branch `ns/<unit>`. A closed one sends the unit to `clean_up` and leaves it stuck. To redo a unit, resume it with `ns run <unit>`, or start over with `ns run <unit> --fresh`.

A change that needs a person (labeled `needs-human-merge`, or touching files that match `[merge] human_review`) is merged only when the person says to.

## Run it so it outlives you

A process you start is a child of your session's shell: when the session ends, is summarised or its tool call times out, it dies mid-unit. Start `ns auto` and any long `ns run` as a user service instead, from the main checkout, through a login shell (`-l`) so `ns` and the toolchains are on `PATH`:

```bash
systemd-run --user --collect --unit=ns-auto --working-directory="$PWD" /bin/bash -lc 'ns auto --merge'
systemd-run --user --collect --unit=ns-run-42 --working-directory="$PWD" /bin/bash -lc 'ns run 42 --gates auto --merge'
```

This needs Linux with systemd. Run `loginctl enable-linger` once, or the user service is stopped with the rest when your last login ends, such as a dropped SSH connection. Without systemd, tell the user the run lasts only as long as you do.

Follow it with `ns wait` and `ns status` below, its printed lines with `journalctl --user -u ns-auto -o cat -f`, and every move in the run log, `runs.jsonl` in `$(git rev-parse --git-common-dir)/ns`. `systemctl --user stop ns-auto` stops it. A run that is killed leaves its unit labeled `status:in-progress`, and `ns status` marks it `"stale": true`; `ns auto` skips it, so resume it with `ns run <unit>`.

Run units one at a time: one `ns auto`, or one `ns run`, never several side by side or an `ns run` beside `ns auto`. Two units run at once can change the same files, such as each writing the next version of the same design file, and then one must start over with `--fresh`. `ns auto` takes its units one at a time.

## What a run prints

`ns run <unit>` prints JSON lines:

- `{"from","to"}`: the unit moved. A `to` of `stuck` means stuck, and `reason` says why.
- `{"waiting":"<state>"}`: it waits at a gate.
- `{"stopped":"usage_limit"}`: it stopped for a usage limit. The unit is left as it was; run it again after the reset.
- `{"blocked_by":[…]}`: open units block it. Run it anyway only with `--ignore-blockers`, and only when the user agrees.

To answer what needs the user, run `ns status --attention`: it lists only the units a person must act on, each with what to do and where. To learn when any unit, or the night, needs you, run `ns wait` in the background instead of re-reading the run log or `ns status` on a timer. It prints one JSON line when a unit gets stuck, waits for a person or merges, or the night ends, and exits; run it again for the next. `ns wait --since <seconds since the epoch>` also reports moves made before it started, such as while you were not waiting.

## Gates

`--gates stop` (the default) makes you the checkpoint: the run stops before each state after the first. Before you run it on, read the artifacts under `.ns/<unit>/` (`build.md`, `evidence.md`, `verify-<n>.md`, `review-<n>.md`, `ship.md`) and `ns log <unit>`, which takes `--state` and `--last`. `--gates auto` goes on without stopping.

## A unit that is stuck

`ns status <unit>` shows the reason, the state and attempt, the checks and what a person must do. Read the artifacts and `ns log <unit> --last` for the detail. By reason:

- `failed`: the state ran out of attempts on failing checks or findings. Read the last evidence, then resume with `ns run <unit>`.
- `went_wrong`: the harness session failed, timed out or left the workspace wrong. Read `ns log`, then resume.
- `inconclusive`: no requirement failed, but a Must could not be proven. `ns status` lists them. Prove them by hand or tell the user; resuming judges the same code again. One marked `AFTER MERGE` only a merge can show: it carries a proposed follow-up, so ask the user whether to move it to a follow-up unit and drop it from this one.
- `max_rounds`: the review still found the work wanting after `[review] max_rounds` rounds, and a comment on the unit lists the open findings. Resuming without a decision runs nothing, unless a person merged its change request: then the unit is taken over to `retrospective` (`docs/STATES.md`). Show the user the findings and run what they decide: `ns run <unit> --decide accept` (ship it as it is), `--decide build --note "<what to do>"` or `--decide close`.
- `base_moved`: the base branch kept moving while the unit tried to merge. Resume with `ns run <unit>` when it has settled.
- `checks_infra`: CI itself kept failing the change request's checks (cancelled, timed out or never started), not the code. Check the forge's CI status, then resume with `ns run <unit>` once it is healthy.

## A unit waiting for a person

It carries `status:waiting-for-human`, and `ns status` shows its change request. Its last move is to `clean_up` with the reason `waiting_for_human`, which is not a failure. Tell the user what it needs. Merge only when they say to. Once it has merged, `ns run <unit>` grades it and cleans up.

To bring its change request up to date with the base branch, run `ns run <unit>` on the `done` unit: it rebases, runs the checks, pushes and prints `refresh` as `current` or `refreshed`, and a conflict or failing check sends the unit back to `build`. `ns status` shows each open change request as `current` or `behind`. Never push to an `ns/<unit>` branch or rename its change request by hand: a change request at a commit the workspace does not hold stops `ns`.
