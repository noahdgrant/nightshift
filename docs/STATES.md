# States

What `ns run`, `ns auto`, `ns retro` and `ns log --json` print is described, event by event and field by field, in [`EVENTS.md`](EVENTS.md).

## `ns auto`

A unit's `status:` label on the forge says where it is, and only `ns` changes it.

`ns auto` holds a per-repository lock, so a second one refuses at once, and every run that took it ends by writing the night's summary file (see the README, "Run it overnight"). The file gives the night's tokens by kind and, on a `Tokens:` line under each unit, the unit's, over the sessions that unit's run kept, not earlier nights'. It never resumes a unit. A unit that is `stuck` is labeled `status:stuck`, so a human looks at it first and resumes it with `ns run <unit>`.

```mermaid
stateDiagram
    state "in-progress: ns run (see below)" as run
    [*] --> triage
    triage --> define : needs-define
    triage --> repro : needs-repro
    triage --> info : needs-info
    triage --> human : waiting-for-human
    triage --> wontfix : closed
    triage --> ready : ready-for-agent
    define --> ready
    repro --> ready
    repro --> define
    repro --> info
    repro --> human
    ready --> run : ns run starts, by ns auto or a human
    info --> triage : answered
    run --> [*] : done, in-progress removed
    run --> stuck : stuck or error
    run --> human : gate or merge-ready
    stuck --> run : a human runs ns run again
    human --> run : a human runs ns run again
```

## Notify

`ns run` runs the command of `[notify]` in the machine's config on three moves of a unit: `stuck` where it sets `status:stuck`, `waiting_for_human` where it sets `status:waiting-for-human` (a gate, or a `done` unit whose change request is still open), and `merged` for a `done` unit whose change request merged. A unit that is resumed does not notify again for a move the run log already holds as `{"unit":..,"notified":<move>}`. The table, the variables and the limits are in the README's "Notify" section.

Each of those moves, and `ns auto`'s `night_ended`, is also written to the run log as an `attention` entry, whether or not `[notify]` is set and every time it happens. `ns wait` reads only those entries, from where the log ended when it started (or from `--since`), and prints the first one that matches; what it prints is in `docs/EVENTS.md`. It reads whole lines only, so a line still being written is never half-read.

## `ns status`

`ns status` says whether `ns` is running a unit right now. `ns run` takes `unit-<n>.lock` in the `ns` state directory and writes its process id and start time into it; `ns auto` runs units through `ns run`, so it does the same. Each unit in the output has `running`, `{"pid":..,"since":..}` while some process holds that lock and `null` otherwise. The operating system's lock decides, not the file: a process killed with SIGKILL leaves the file with its old pid, and the next `ns status` reads `running: null`. A unit labeled `status:in-progress` with `running: null` also has `"stale": true`, a run that died without a trace; no other unit has the key. `ns status` holds a shared lock on the file for an instant and removes no file; `ns run` steps past that instant with a few short tries, so reading never stops a run or keeps one from starting. It does not stop, resume or take over a stale unit; `ns run <unit>` resumes it, and it does not say whether `ns auto` itself is running.

`ns status <unit>` prints one JSON object for one unit and changes nothing; `ns status` with no unit prints the list above. The object has `unit`, `title`, `status`, `state`, `moved_at`, `running` and `change_request` as in the list, and:

- `attempt` and `max_attempts`: which attempt of its state the unit is in, or was stuck in, and `[run] max_attempts`. The run log records the attempt every move leads to, as `ns run` counts it, so a run stopped at a gate and resumed starts again at 1. `null` for a unit that never ran or is `done`.
- `change_request.checks`, for an open change request: `{"state":"passing"}`, `{"state":"pending"}` (also when no check is reported yet) or `{"state":"failing","failing":[names]}`.
- `stopped`, for a unit whose last move is to `stuck`: `{"reason":..,"state":..}`, the reason (`failed`, `went_wrong`, `inconclusive`, `base_moved` or `checks_infra`) and the state it was stuck in.
- `needs`, for a unit that waits for a person and whose workspace exists: `{"review":[..]}` names each file of an open change request that matches `[merge] human_review` or touches a human-review region, as `ship` words it; `{"unproven":[..]}` lists the Must requirements the last verification left unproven, for a unit stuck as `inconclusive`. A unit that waits for another reason (hardware, credentials, a decision) has no `needs`, because `ns` does not know what the person must do.
- `tokens`: the totals of `input`, `output`, `cache_read` and `cache_write` over the unit's kept sessions, which are the sessions that have ended (a running session is kept when it ends), kept apart and never summed; `known` and `unknown` count the sessions whose tokens could be read and those whose could not, which are left out of every total and never counted as zero; and `by_state`, the same for each state (`build`, `verify`, `review`, `retrospective` and the rest). With no known session the four totals are absent.
- `artifacts`, when the workspace exists: the paths of `build.md`, the latest `verify-<n>.md` and the latest `review-<n>.md`, each when it exists.
- `findings`, when a verification or a review has run: `verification` counts the requirements the latest verification found FAIL or INCONCLUSIVE, and `review` counts, per session, the findings of the latest review (each ends in a `Fix level:` line). `--findings` adds `text` with the findings themselves.

A unit that does not exist is an error that names it, with a non-zero exit.

## `ns run`

The table in `cli/src/state.rs` is the source of truth.

`ns run <unit>` resumes a unit at the state it stopped or got stuck in. A unit stuck in `verify` or `review` whose workspace is exactly as the last build left it resumes at `build` instead: the check would judge the same code again, so the build is told the failing findings and changes it.

Before it resumes a unit stuck in `build`, `verify`, `review` or `ship`, `ns run` asks the forge for a change request whose head branch is `ns/<unit>`, so it recognises one a person opened by hand. An open one is taken over: the unit goes to `ship`, which rebases, waits for the change request's checks and merges when the merge policy allows, and then `retrospective` and `clean_up` run when it merged; `build`, `verify` and `review` do not run again. One that has merged goes to `retrospective` and then `clean_up`, not straight to `clean_up`. One closed without merging goes to `clean_up` too, which reports it, removes nothing and leaves the unit `stuck`. With none, the unit resumes as above. An open or merged change request must be at the commit the workspace holds; otherwise `ns` stops and changes nothing, so it does not overwrite what the person pushed. A unit stuck in `ship` with an open change request resumes at `ship` as before, because `ns` opened that change request itself, and one stuck in `clean_up` is not asked. A take-over prints and logs `{"unit":..,"took_over":<number>}`. `ns auto` never takes a unit over.

```mermaid
stateDiagram
    [*] --> setup
    setup --> build
    build --> verify
    verify --> review
    review --> ship
    ship --> retrospective : merged
    ship --> clean_up : not merged
    retrospective --> clean_up
    clean_up --> done
    done --> [*]

    verify --> build : build is wrong
    review --> build : findings
    ship --> build : checks failed twice
    setup --> setup : state went wrong
    build --> build : state went wrong
    verify --> verify : check went wrong
    review --> review : state went wrong
    ship --> ship : state went wrong, or CI failed the checks twice
    clean_up --> clean_up : state went wrong

    setup --> stuck : out of attempts
    build --> stuck : out of attempts
    verify --> stuck : out of attempts
    review --> stuck : out of attempts
    ship --> stuck : out of attempts
    clean_up --> stuck : out of attempts
    stuck --> [*]
```

Each move is one line of JSON, `{"unit":..,"from":..,"to":..,"to_attempt":..}`, and a state that produced facts adds them to the move out of it, so a parent session at a gate decides from the stream without opening files:

- `verdict`, `findings` and `artifact` on the move out of `verify` and out of `review`. `verdict` is `PASS`, `FAIL` or `INCONCLUSIVE` (a harness verdict of `ERROR` adds no `verdict` field). `findings` counts the requirement sections the verification found FAIL or INCONCLUSIVE, and for a review the findings of every session that stand added up (each finding ends in a `Fix level:` line; one its verifiers did not confirm is counted in `not_confirmed` instead). `artifact` is the path in the workspace of the notes the state kept: `verify-<n>.md` or `review-<n>.md`.
- `sessions` on the move out of `review`: one `{"name":..,"verdict":..}` for each review session, so a gate shows which area failed.
- `not_confirmed` on the move out of `review`: how many findings the verifiers did not confirm.
- `artifact` alone on the move out of `build`: the path of `build.md`, the build summary. A build has no verdict or findings.
- The `waiting` event printed at a gate with `--gates stop` repeats the `verdict`, `findings`, `not_confirmed`, `artifact` and `sessions` of the move just before it.

A state with no such fact (`setup`, `ship`, `retrospective`, `clean_up`) adds no field, and its `waiting` event is only `{"unit":..,"waiting":..}`. The facts are printed and not written to the run log, so `ns log`, `ns status` and the night's summary read the same lines as before; every name and field printed before is unchanged.

A usage limit on the harness lasts hours, so it is not a state going wrong: it never costs an attempt and never labels a unit `status:stuck`. When the harness says when the limit resets, `ns run` and `ns auto` print that they are waiting and until when, wait, and make the call again in the same state. When the reset is after the `--until` time of `ns auto`, or the reply gives no reset time that can be read, the run stops with the unit as it was (its status label given back, nothing logged) and says why; `ns auto` then stops cleanly with `{"stopped":"usage_limit"}`, and it does not count toward the units in a row that went wrong. Triage and troubleshooting in `ns auto` do not wait: a usage limit there stops the night the same way. A 429 or "rate limit" that is not a usage limit is still repeated after 2 and then 4 seconds.

While a harness session runs, `ns run` (and so `ns auto`, for each unit it runs) prints the session start, heartbeat and session end lines of `docs/EVENTS.md` as they happen and appends each to the run log, so a parent session can tell a working harness from a hung one. The end line is printed however the session ends: finished, timed out, a usage limit or a harness that failed. `--heartbeat-seconds` sets the heartbeat interval and `0` turns it off.

A session started again after the service had a bad moment prints its own lines with the next `n`. After a usage limit is waited out, the new session has the same `n` again, because the one that hit the limit is not kept. These lines have no `to` key, so they never change where a unit resumes.

A build that leaves several commits on the branch is not sent back. `ns` resumes the build's own session and tells it to squash them into one commit with a message that summarises all of them; that costs no attempt, and the run log records `"squash":"squashed"` or `"squash":"unresumable"` with the commit count. When the session cannot be resumed (no session id, or the harness fails), the unit is `stuck` with the reason `went_wrong`. A squash that still leaves several commits fails the build as any other, and spends an attempt.

The sessions of `build`, `verify` and `review` are shown the unit's comments from the team after its description, oldest first, each with its author and date, and those `ns` posted marked as its own. Comments from outside the team are left out. When their text comes to more than `COMMENTS_LIMIT` in `cli/src/forge/mod.rs`, the oldest are left out and a line says how many and where to read them. Every comment `ns` posts starts with its disclosure line, which is how it tells its own.

`verify` ends in one of three verdicts. `VERDICT: PASS` goes on to `review` and `VERDICT: FAIL` goes back to `build`. `VERDICT: INCONCLUSIVE` means no requirement failed but at least one **Must** requirement could not be proven from the workspace (a live service, credentials, behavior only CI shows). A Should or Could that could not be proven is listed in the evidence under `Not proven (Should, Could)` and does not change the verdict, so with every Must proven the verdict is PASS; one that fails still makes it FAIL. A requirement with no priority stated counts as a Must. It runs `verify` once more, shown the unproven requirements, and that verification's verdict decides as usual. When the second is inconclusive too, the unit is `stuck` with the reason `inconclusive` in the run log and `status:stuck`, and a comment on the unit lists the Must requirements still unproven and what would make each checkable. The second verification counts against `max_attempts`, so with 1 the unit is stuck after the first. A unit stuck this way resumes at `verify`, not `build`, for the build has nothing to change. A person answers in a comment on the unit: `verify` is shown it, and the resumed run prints and logs `{"unit":..,"comments_since_stuck":<n>}` when the team commented after the unit got stuck.

`review` reads the change in six review areas: correctness, security, spec, tests, architecture, and docs and comments. `[review] sessions` in `.nightshift/nightshift.toml` is 1, 3 or 6 (3 by default; anything else is an error and nothing runs) and sets how the areas are shared among harness sessions, run one after another:

- **1**: one session reviews all six areas.
- **3**: behavior (correctness, security), requirements and tests (spec, tests) and maintainability (architecture, docs and comments).
- **6**: one session for each area.

Each session ends in `VERDICT: PASS` or `VERDICT: FAIL`. The review is `FAIL` when any session fails and `PASS` only when all pass, and `review-<n>.md` keeps a section for each session with its findings and verdict. A session that goes wrong (the harness did not finish, no verdict) makes the review go wrong: the state runs again from its first session. A session that ends `FAIL` has each of its findings checked before the review decides: `[review] verifiers` sessions (3 by default; `1` is a single verifier, `0` turns the check off; a value that is not a whole number of at least 0 is an error and nothing runs), none of them the one that raised it, are each shown the finding, the unit, the build summary, the diff and the coding standards, and answer `CONFIRMED` or `NOT CONFIRMED` with a reason. A majority confirms the finding, a tie does not, a verifier that gives no answer or whose session fails counts as confirming, and a verifier that changes the workspace makes the review go wrong. A line `- Verification: confirmed` or `- Verification: not confirmed`, with the count and each verifier's reason, goes under the finding in `review-<n>.md`. A session that ends `FAIL` none of whose findings is confirmed passes, unless it holds an earlier finding marked **Still open**, which no verifier judges; a session that ends in any other verdict keeps it; a session that fails with no finding in the form the skill asks keeps its FAIL. The verifiers run inside the review, so they cost no attempt. Where a finding starts and ends is as `findings::spans` in `cli/src/states/findings.rs` reads it. After a `FAIL` the build is told every session's findings that stand, and the next review shows each session only its own findings that were not met and were not left unconfirmed.

The first review of a unit reads the whole change. From the second, each session's prompt adds a section `# Changed since the last review` with the diff from the commit the previous review saw (kept as `review.head` with the unit's other notes) to the head. A new Important finding must be a defect that diff introduced; one already there when the last review read that code is not raised. A Critical finding is raised wherever it is. A review reads the whole change instead when no such commit was kept or the diff to it cannot be made (for example the commit is gone); a diff with no change says so.

From the second review, a session whose section in the last review passed, and whose areas that diff does not reach, does not run again: its section, PASS and all, is kept as it was. Every area is reached by a change to code; only spec and docs and comments are reached by a change to a doc alone, so a rework that changes only docs re-runs only those. `reaches` in `cli/src/states/review.rs` says what counts as a doc. A diff it cannot read reaches every area. A session that did not pass always runs, and a first review or one that reads the whole change runs every session. The run log records `{"unit":..,"state":"review","round":<n>,"read":"whole"|"since_last","ran":[..],"kept":[..]}` for each review, with the names of the sessions that ran and of those that kept their earlier verdict.

When `ship` sends the unit back and the build leaves the code as the last review that passed saw it (the diff from the commit that review saw reaches no review area, so in practice the same tree, as after a fix to the title or a CI job that failed on a download), the unit goes straight back to `ship`: the move from `build` to `ship` has the reason `unchanged`, and the run log records `{"unit":..,"state":"build","skipped":["verify","review"],"why":..}`. A build that changes the code goes through `verify` and `review` as usual, and the review reads only the diff since the commit it passed.

Each finding says where its fix is made, on a `Fix in:` line: `repository` or `summary` (`findings::summary_only` reads it; a finding with no such line is `repository`, and so is one at `Fix level:` `code` or `check`, whatever its `Fix in:` line says). When a review fails and every finding that stands is `summary`, for example a `## Defend this` the diff contradicts, the unit does not go back to `build`. Inside the same review, one session is shown those findings, the build summary and the diff, and its reply becomes the new `build.md`; it must change no file, and one that does, or does not finish, makes the review go wrong. Then only the sessions that raised the findings run again, each shown its own findings, the new summary and the diff, and judge only whether the summary is now true to the change, a finding whose defect is in the code staying open however the summary describes it; every other session keeps its verdict, and `verify` does not run. That review is kept as the next `review-<n>.md` and decides the move: a pass ships, and a session that still finds the summary wrong sends the unit to `build` as any failed review does. None of it costs an attempt. A `summary` finding raised with one that is `repository`, an earlier finding still open, or a session that ended in anything but `FAIL` goes to `build` as before. The run log records `{"unit":..,"state":"review","round":<n>,"summary_fix":"rewritten","rechecked":[..]}`, with the round the rewritten summary is judged in and the names of the sessions that judged it.

`ship` titles the change request it opens with the subject of the build's commit, the Conventional Commit title that becomes the commit on the base branch when it is squash-merged, and retitles a change request already open whose title differs, so a rebuilt commit and its change request agree; a merged change request keeps its title. `ship` merges the change request only when asked to (`--merge`) and when no file the branch changed matches `[merge] human_review` in `.nightshift/nightshift.toml`. Otherwise it labels the change request `needs-human-merge` and leaves it for a person. Before it pushes, `ship` rebases the branch onto the base branch if that has moved, moves the recorded base to the new tip, and runs the checks on the result (the human-review markers first, then `.nightshift/check`); a conflict (the evidence names the files) or a failing check goes back to `build`, and `verify` and `review` do not run again for a clean rebase; the commit the last review saw moves to the rebased head. A unit left for a person is brought up to date too: `ns run` on a `done` unit whose change request is still open does the same rebase, check and push, waits for the change request's checks, and prints `refresh` as `current` or `refreshed`; a conflict or failing check puts the unit back at `build` with the evidence in the printed move. It does so once per base tip (the run log keeps the tip), never from `ns auto`, and `ns status` shows each open change request as `current` or `behind` its base. A unit that is going to merge takes a lock on the repository before it fetches the base branch and holds it until the merge is made or the unit leaves `ship` (back to `build`, `stuck`, or the process ends), so units merge one at a time; a unit left for a person never takes it. Under the lock `ship` fetches the base branch again before the merge and, if a merge from outside `ns` moved it, goes round again; after `[merge] max_base_moves` moves the unit is `stuck` with the reason `base_moved`. The merge names the head commit that passed. `[merge] queue = false` turns all of this off.

When a check on the change request fails, `ship` waits for the others to finish and the forge runs the failed ones again once, and `ship` decides on the result: a check that passes when run again is not a failure. A check that fails again for the code sends the unit back to `build`. When every check that failed again was cancelled, timed out or never started, CI itself failed it, not the code: `ship` runs again with the reason `checks_infra`, which spends an attempt of `ship` and not of `build`, and the unit is `stuck` with that reason once they run out. A refresh of a `done` unit whose checks CI itself failed stops with an error and leaves the unit `done`; the next `ns run` of it finds the branch current and the checks failed by CI, runs them again the same way, and prints `refresh` as `rechecked` when they pass. The run log records each rerun and its result.

`retrospective` looks back at a unit whose change `ship` merged and keeps a grade for it, so how well the factory works can be measured. A unit whose change waits for a person to merge has not reached it yet: `ship` goes straight to `clean_up` with the reason `waiting_for_human`, which keeps the workspace, and so does a change request closed without merging, which is never graded. The first time `ns run <unit>` or `ns auto` finds that a person merged the change request of a `done` unit, the same retrospective grades it from the workspace before `clean_up` removes it, and the run log gets `{"unit":..,"merged":<number>,"merged_at":..}` so `ns grades` counts it as merged. `ns retro <unit>` does the same on demand, also for a `stuck` unit, and leaves the workspace for `ns run` to clean up. A unit is graded once: a retrospective finds grades of the unit in `grades.jsonl` already and does nothing. The state runs one read-only harness session in the unit's workspace, shown the unit's title and description, the build summary, the diff of the change, the notes under `.ns/<unit>/` and the kept sessions of the unit, each rendered as `ns log` shows it. A session's text longer than a fixed size (`SESSION_TEXT_LIMIT` in `cli/src/states/retrospective.rs`) is cut from the middle, with the cut marked. The session grades the unit by every rubric in force: the default rubrics, the markdown files in `rubrics/` that are built into the binary like the skills, and the repository's own, the files `docs/agents/rubrics/<name>.md` in the unit's workspace. A file named like a default replaces it; any other name adds a rubric. A repository file that is not valid (the README says what it holds, `cli/src/rubric.rs` checks it) is left out of that retrospective, the others are still graded, and the run log gets a `skipped` line naming the file and what is wrong. `ns check` fails, naming the file, on an invalid file there. The reply ends with one line per rubric in force, `GRADE: <rubric> <score> <reason>`, and each is appended as one JSON line to `grades.jsonl` in the repository's `ns` state directory, next to the run log: `unit`, `rubric`, `score`, `pass` (the score reaches the rubric's `pass`), `reason`, `version` (of `ns`), `base` (the base branch's commit when graded), `at`, `sessions` and, when one was given, `model`. `sessions` has one entry for each kept session of the unit, the retrospective's own included: its `state`, its `model` and its `tokens` (`input`, `output`, `cache_read` and `cache_write`, kept apart and never summed), read from the transcript's final `result` event, or, for a session that ended without one, from the last usage of each assistant message. The model is the first one a message names; what a transcript does not say is `null`, and a session with `null` tokens is left out of every total. A retrospective whose own transcript is not kept has `null` for both. A line written before `sessions` existed has none and counts as having no data. Grades are never pruned, and pruning transcripts does not touch them.

The change has merged, so a retrospective that goes wrong never makes the unit `stuck` and never costs an attempt. A rubric with no valid grade line is not stored and the run log's `skipped` line names it; the others are stored. When the session fails, times out or gives no valid grade line at all, `ns` appends `{"unit":..,"retrospective":"skipped","reason":..}` to the run log and the unit goes on to `clean_up`. The state has one go and is not tried again. `[retrospective]` in `.nightshift/nightshift.toml` has `enabled` (true when absent; with `false` the state is skipped and the run log says `skipped` with the reason `disabled`) and `model` (the harness's default when absent; `--model` beats it). A value of the wrong type is an error, and `ns` stops before it runs anything.
