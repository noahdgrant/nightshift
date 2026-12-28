# Events

What `ns unit run`, `ns runner start`, `ns runner stop`, `ns unit grade`, `ns unit stop`, `ns unit wait`, `ns unit log --json`, `ns session list`, `ns session show`, `ns signal run`, `ns scan run`, `ns scan list` and `ns event list` print on stdout, for a session or a script that reads it. Each event is one JSON object on one line. What `ns` writes to stderr is not described here and is not a contract.

A test (`cli/tests/cli/events.rs`) runs the commands through the fakes and compares what they print with the tables below. It fails when `ns` prints an event or a field that is not listed, when a listed one is never printed, and when a field has a type that is not listed.

## The contract

- A field is added and never renamed or removed. A reader ignores fields it does not know.
- A break (a field renamed or removed, a type changed, an event dropped) is deliberate, and the commit says so: its title or body names the event and the field.
- There is no version field on an event. The version of `ns` is the version of the contract.
- The types are JSON types. A field is present when its row says nothing else; one that is printed only sometimes says when.
- `unit` is a number on every event, as on every other line `ns` prints, so a script matches a unit across commands without converting it. The events of a run's states once printed it as a string; that changed as a deliberate break.

The `areas`, `records`, `squash`, `read`, `scope`, `judged`, `carried_from`, `pushing`, `pushed`, `put_back`, `skipped`, `lap`, `notified`, `notify`, `holds`, `risk`, `risk_label`, `eval_case` and `attention` entries, and the one with `merged_as` (see `docs/STATES.md`), that `ns unit run` and `ns runner start` append to the run log are not printed by them, so they are not events here. `notified` and `notify` are described under Notify in `docs/STATES.md`; `ns unit wait` prints an `attention` entry as described under `ns unit wait`. A `risk` entry is the risk classifier's answer on the change `ship` is about to merge: `{"unit":"<unit>","commit":"<the commit it was asked about>","base":"<the commit its diff was taken from>","risk":"hold"|"pass"|"failed","reason":"<one sentence>"}`, where `failed` is a session that gave no answer while the risk classifier only records. A `records` entry says which spec and plan the next session of the unit works from, and is written before a `build`, `verify` or `review` when it differs from the last one: `{"unit":"<unit>","records":{"spec":<record or null>,"plan":<record or null>}}`, a record being `{"fingerprint":"<as ns unit show gives it>","written":<when its comment last changed>,"approved":<when a person approved it, or null>}`, in seconds since the epoch. The `judged` entry of a review has `departed`, `true` or `false`, when the review says whether the change departs from the plan. A `risk_label` entry, `{"unit":"<unit>","state":"ship","change_request":<number>,"risk_label":"added"|"removed"}`, says that `ship` put `needs-human-merge` on the change request for the classifier's hold, or took that one off; a label with no `added` is somebody else's, and `ship` leaves it. `ship` writes `holds`, every reason a person must merge the change request, when it leaves one open, with `--merge` or without it, and `ns unit run` when it brings the change request up to date, each only when they differ from the last ones written since the last build: `{"unit":"<unit>","state":"ship","holds":[<sentence>,..]}`, with an empty list when there is no reason. The supervisor hook writes one more `attention` entry, `merge_approved`, for each merge an approval let through, and `ship` writes it, and does not print it, for a merge it made under `--merge` that an approval allowed (with the branch as `change_request`): `{"attention":"merge_approved","unit":"<unit>","change_request":"<name as the command gave it>","approval":"unit"|"all","note":<string or null>}`; `ns unit wait` ignores it. `ns unit approve` prints one JSON line for each approval it changes: `{"unit":<n>,"approved":"unit","note":..}`, `{"approved":"all","until":<RFC 3339>,"note":..}`, `{"unit":<n>,"revoked":true}` or `{"revoked":"all"}`. With `--spec` or `--plan` it approves no merge and prints `{"unit":<n>,"approved":"spec"|"plan","fingerprint":..,"by":<the account it is recorded as>,"next":<what to run>}`.

## `ns unit run`

`ns unit run <unit>` prints one event for each thing it does, in order, as it does it. A reader tells the events apart by the field they have: `blocked_by`, `waits_for_approval`, `waits_for_areas`, `took_over`, `merged`, `comments_since_stuck`, `decided`, `waiting`, `unreviewed`, `not_merged`, `waits_for`, `waits_for_place`, `waits_for_disk`, `rerun`, `rebase`, `base_refused`, `base_rechecked`, `stopped`, `offer`, `session`, `heartbeat`, `from`, or else `state`. `ns runner start` prints the events of the units it runs in the same way, among its own. Events of units that run at once are interleaved, each a whole line that carries its `unit`.

### `ns unit run: state`

Printed when a run begins at a state, when it resumes there, and when it finishes: the last line of a run that reached `done`. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state the run is in: `setup`, `build`, `verify`, `review`, `ship`, `retrospective`, `clean_up` or `done`. |

### `ns unit run: offer`

Printed under `--supervised` when a state needs a session: `ns` starts none, and the run waits until a supervisor claims the offer with `ns session start` and ends it with `ns session end`. An offer no one claims is waited for for ever, or under `ns runner start --supervised --until` until that time, when it is removed; a claimed one that does not end within `--harness-timeout-seconds` is a session that timed out, as a headless one is. A state that needs several sessions at once, such as a review with its sessions, prints one line for each offer, all before any ends, and waits for every one; a review then does the same for its first verifiers, and again for any more it needs once those have voted; a supervisor may run them side by side. After `ns session stop --usage-limit` the same offer is printed again once the limit resets. Its `session start` is printed once the run sees it claimed, and its `session end` once it ends, with the tokens and model of the transcript `ns session end` found; no `heartbeat` is printed for it. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `offer` | `string` | The offer's id, `<unit>-<state>-<n>`, `n` being the number its transcript is kept under. |
| `state` | `string` | The state the session runs for. |

### `ns unit run: session start`

Printed when a harness session starts. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `session` | `string` | Always `start`. |
| `state` | `string` | The state the session runs for. |
| `n` | `number` | The number the session's transcript is kept under, from 1. |
| `model` | `string or null` | The model the session uses; `null` is the harness's own. |
| `effort` | `string or null` | The effort `ns` gave the session; `null` is the harness's own. In a supervised run it is the one `ns` would choose: the supervisor starts the session, and `ns` does not learn the effort it ran at. |

### `ns unit run: heartbeat`

Printed every 60 seconds while a session runs (`--heartbeat-seconds` sets the interval, `0` turns it off). Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `heartbeat` | `string` | The state the session runs for. |
| `seconds` | `number` | The seconds the session has run. |
| `last_tool` | `string or null` | The name of the last tool the harness ran; `null` before it has run one. |

### `ns unit run: session end`

Printed when a session ends, however it ends: finished, timed out, a usage limit or a harness that failed. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `session` | `string` | Always `end`. |
| `state` | `string` | The state the session ran for. |
| `n` | `number` | The number the session's transcript is kept under. |
| `seconds` | `number` | The seconds the session ran. |
| `model` | `string or null` | The model the session's transcript records; `null` when it records none. |
| `tokens` | `object` | `input`, `output`, `cache_read` and `cache_write`, each a number or `null` when the harness's stream does not report that kind. Never summed across kinds. |

### `ns unit run: move`

Printed when a unit moves from one state to another, and also written to the run log. A move that goes on to the next state has no `attempt` and no `reason`.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `from` | `string` | The state the unit leaves, or `stuck`. |
| `to` | `string` | The state the unit moves to: the next one, an earlier one to try again, or `stuck`. |
| `to_attempt` | `number` | Which attempt of `to` this will be, from 1. Not on the move that sends a finished unit back to `build` after a refresh failed, or to `verify` or `ship` with the reason `unreviewed`. |
| `attempt` | `number` | Which attempt of `from` just ended. Only on a move that is not to the next state. |
| `reason` | `string` | Why the move is not to the next state: `failed`, `went_wrong`, `inconclusive`, `max_rounds` (review still found the work wanting in its last round, as `[review] max_rounds` counts them; the unit waits for a person's decision), `base_moved`, `unreviewed` (`ship` found the unit's branch at a commit the last verification and review did not both pass, so the unit goes back to `verify`, or is `stuck` once that has happened more than `[run] max_attempts` times in the run, or at once when it has no build summary; from `clean_up` or `done`, the refresh of a finished unit found it), `checks_infra` (CI itself failed the change request's checks: cancelled, timed out or never started, also when run again), `conflict` (the unit could not be rebased onto a base branch another merge moved, by `ship` or before `build`, `verify` or `review`, so the unit goes back to `build` to resolve it; it spends no attempt, so `to_attempt` is the attempt `build` was already in), `waiting_for_human` (`ship` left the change request for a person to merge, so the unit goes to `clean_up` without a retrospective and the run ends there with a `waiting` event; nothing failed), `unchanged` (`build` left the code as the last review that passed saw it, so the unit goes straight to `ship` without `verify` or `review`; or the full verification that `verify_full` asked for passed, so it goes there without another `review`), `verify_full` (`review` passed, but the verifications since the last full one were narrowed, so the unit goes back to `verify` for a full one before `ship`; nothing failed), or a sentence when a stuck unit goes back to `build` because nothing changed since the check failed. Only on a move that is not to the next state. |
| `model` | `string or null` | The model the session of `from` used; `null` is the harness's own. Only on a move out of `build`, `verify` or `review`. |
| `effort` | `string or null` | The effort `ns` gave the session of `from`, or in a supervised run would choose for it, as on `session start`; `null` is the harness's own. Only on a move out of `build`, `verify` or `review`. |
| `verdict` | `string` | `PASS`, `FAIL` or `INCONCLUSIVE`, as the state judged. Only on a move out of `verify` or `review`, and on the `waiting` event after it. Left out when the evidence has none of these three, for example `ERROR`. |
| `findings` | `number` | The findings the state counted, summed over review sessions; for `review`, only those that stand, not those its verifiers did not confirm. An earlier finding still open counts again in each review that leaves it open. On every move out of a `verify` or `review` that judged the change, with or without `verdict`: not when the rebase before it sent the unit to `build` first. |
| `not_confirmed` | `number` | The findings of a review its verifiers did not confirm, summed over review sessions. Only on a move out of `review`. |
| `artifact` | `string` | The path in the workspace of the notes the state kept: `verify-<n>.md`, `review-<n>.md` or `build.md`. Only on a move out of `build`, `verify` or `review`. |
| `sessions` | `array` | One `{"name":..,"verdict":..}` for each review session; a session's `verdict` is left out when its evidence has none of the three, for example `ERROR`. Only on a move out of `review`. |
| `outstanding` | `array` | The ids, such as `R2`, of the requirements the verification left to be checked once the change has merged. Only on a move out of `verify` that left any, and on the `waiting` event after it. |
| `change_request` | `string` | The address of the change request `ship` left for a person to merge. Only on the move out of `ship` with the reason `waiting_for_human`. |
| `conflicts` | `array` | One `{"file":..,"commit":..}` for each file the rebase onto the base branch conflicted in: its path, and the newest commit on the base branch since the unit's branch left it that changed it. `commit` is left out when no commit there changed the file by that name, as when the unit's own commit renamed it. Only on a move with the reason `conflict`, and on the move back to `build` that a refresh's conflict causes. |
| `error` | `string` | What `from` failed with, the text `ns` printed on stderr. For a push that failed it holds the last 4000 bytes of each of its stdout and stderr, so what a hook that stopped it printed: text to read, that nobody vetted. Only on a move with the reason `went_wrong`, and left out when a build session that left several commits could not be resumed. |
| `evidence` | `string` | The text of `evidence.md`, why the refresh failed. Only on the move from `clean_up` back to `build` that a failed refresh causes. |

### `ns unit run: waiting`

Printed when the run stops before a state because gates ask it to (the default), and the next `ns unit run` goes on from there. Also the last line of a run whose change request `ship` left for a person to merge, gates or not, and of each `ns unit run` of the unit while the change request is open. Once it has merged, the next `ns unit run` grades the unit, cleans up and moves it to `done`. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `waiting` | `string` | The state the unit waits to run, or `merge` when it waits for a person to merge its change request. |
| `change_request` | `string` | Only with `merge`: the address of the change request. |
| `refresh` | `string` | Only with `merge`, when the run is not from `ns runner start`: `current` when the change request was up to date with the base branch, `refreshed` when `ns` rebased it and the checks passed (the change request's and, unless `[ship] recheck_locally` is `false`, a local run first), `rechecked` when it was up to date but CI itself had failed its checks (or, with `recheck_locally` `false`, they had failed or not finished), and they then passed. A unit an older `ns` logged as `done` with its change request open gets it on its `state` line. |
| `approvals` | `string` | Only with `merge`: as on `not_merged` below, when two people have not both approved the change, and `--merge` and `ns unit approve` allow the merge or `[merge] queue` is `false`. |
| `verdict` | `string` | Repeated from the move just before, when it had it. |
| `findings` | `number` | Repeated from the move just before, when it had it. |
| `not_confirmed` | `number` | Repeated from the move just before, when it had it. |
| `artifact` | `string` | Repeated from the move just before, when it had it. |
| `sessions` | `array` | Repeated from the move just before, when it had it. |
| `outstanding` | `array` | Repeated from the move just before, when it had it. |

### `ns unit run: took_over`

Printed when `ns unit run` finds that a change request for the unit's branch exists, opened by a person, and takes it over. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `took_over` | `number` | The number of the change request. |
| `commit` | `string` | The change request's last commit, which `ship` then takes for one that passed. |
| `merged_at` | `number` | Only when the change request has merged: when, in seconds since the epoch. |

### `ns unit run: merged`

Printed when `ns unit run`, `ns runner start` or `ns unit grade` finds that a person merged the change request `ship` left for them, just before the retrospective grades the unit. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `merged` | `number` | The number of the change request. |
| `merged_at` | `number` | When it merged, in seconds since the epoch, when the forge says. |

### `ns unit run: after_merge`

Printed when `ns unit run`, `ns runner start` or `ns unit grade` has checked, after the merge, a requirement the verification left outstanding: one line for each. A requirement left `unchecked` is checked again by `ns runner start` at the start of each of the next nights, with no unit running, and each of those checks prints one more line for it (see `docs/STATES.md`). Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `after_merge` | `string` | The requirement's id, such as `R2`. |
| `result` | `string` | `confirmed`, `failed` or `unchecked`. |
| `item` | `string` | The requirement's `AFTER MERGE` line. |
| `reason` | `string` | What the check saw, or why it could not look; for an `unchecked` one, what would prove it. |
| `section` | `string` | The requirement's section of the verification. Only on an `unchecked` one, which is checked again once the workspace it was read from is gone. |
| `follow_up` | `number` | The number of the unit filed for it. Only on a `failed` one whose unit could be filed. |

### `ns unit run: comments_since_stuck`

Printed when `ns unit run` resumes a unit stuck as `inconclusive` that has comments from the team, not posted by `ns`, posted or edited after the move to `stuck`, so a person can tell `verify` is shown their answer. A changed spec or plan counts too, whoever wrote it. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `comments_since_stuck` | `number` | How many such comments there are. |

### `ns unit run: decided`

Printed when `ns unit run --decide` acts on a unit whose review still found the work wanting after `[review] max_rounds` rounds, or, for `build`, on a unit that stopped for another reason. Also written to the run log. For `accept` and `build` it is the move out of where the unit was, which `ns unit run` resumes from; for `close` it moves nothing.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `decided` | `string` | `accept`, `build` or `close`, as `--decide` said. |
| `from` | `string` | `stuck`, or for `build` also the state a unit that is not stuck stopped in: `clean_up` for one that waits for a merge, `done` for one whose change request is still open. Not for `close`. |
| `to` | `string` | `ship` for `accept`, `build` for `build`. Not for `close`. |
| `note` | `string` | The `--note` that `build` is told. Only for `build`. |

### `ns unit run: blocked_by`

Printed, and nothing else runs, when open units block the unit and `--ignore-blockers` is not given. The exit status is not zero. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `blocked_by` | `array` | The numbers of the open units that block it. |

### `ns unit run: waits_for_approval`

Printed, and nothing else runs, when a unit that has not started waits for a person to approve its spec or its plan, or for `ns` to judge whether it may go without a spec; its status stays as it was. Also printed when the spec or the plan of a unit that runs has changed and waits: the run stops before the next session and the unit becomes `status:waiting-for-human`. The exit status is not zero. Also written to the run log. `ns runner start` prints it for each ready unit it passes over, again when the reason changes, and does not write it to the run log; the unit stays ready and the night goes on.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `waits_for_approval` | `string` | Why the unit waits. From `ns runner start` it ends with what to do. |
| `next` | `string` | What a person does about it. Not from `ns runner start`. |

### `ns unit run: waits_for_areas`

Printed, and nothing else runs, when other units have taken an area of a unit that has not started, and `--same-area` is not given. The exit status is not zero. Also written to the run log. `ns runner start` prints it for each ready unit it passes over, again when what the unit waits for changes, and does not write it to the run log; the unit stays ready and the night goes on.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `waits_for_areas` | `array` | One `{"unit":..,"area":..}` for each area it shares with a unit that has taken it: that unit's number and the `area:` label. |

### `ns unit run: not_merged`

Printed when `ship` does not merge the change request, so a person does: the change touches a path that has an owner in `CODEOWNERS` or that `[merge] two_approvals` names, the risk classifier held it, the unit's recorded base was refused or could not be checked (`base_refused`, below), or the base branch kept moving. Also written to the run log, except when the base branch kept moving.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | Always `ship`. |
| `not_merged` | `string` | Why, in a sentence. |
| `approvals` | `string` | How many approvals of two people the change still waits for, on which commit, and whether enough people can give one. Only when `[merge] two_approvals` asks for them and they are not all there. |

### `ns unit run: unreviewed`

Printed when `ship`, or the refresh of a unit waiting for a merge, finds the unit's branch at a commit that the last verification and review did not both pass. Nothing of it is pushed, and a move to `verify`, or to `stuck`, follows, or to `ship` for a unit that waits for a merge and has no build summary ([`STATES.md`](STATES.md) has the rules). Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | Always `ship`. |
| `unreviewed` | `string` | The commit the branch is at. |
| `reviewed` | `string` | The commit the last review passed, or `ns` took over from a person. Left out when the run log holds none. |
| `why` | `string` | What it means, in a sentence, and what a person can do when the unit has no build summary. |

### `ns unit run: waits_for`

Printed when the unit waits in `ship`, before it rebases and merges, for another unit that reserved the next merge (see [`STATES.md`](STATES.md)), again when it is another unit it waits for, and once the wait is over. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | Always `ship`. |
| `waits_for` | `number or null` | The number of the unit that merges first; `null` when the wait is over and the unit goes on. |

### `ns unit run: waits_for_place`

Printed before anything else when `[run] max_running` units already run in the repository, and again when the units it waits for change. The run starts when a place is free and every unit in `ahead` has one. Also written to the run log. A unit that `ns runner start` runs has its place already and never prints it.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `waits_for_place` | `array` | The numbers of the units that run now, which have every place there is, or all but those kept for `ahead`. |
| `ahead` | `array` | The numbers of the units that began to wait earlier and start first, first to start first. |

### `ns unit run: waits_for_disk`

Printed when there is a place and the filesystem that holds the workspaces has less free space than `[run] min_free_disk`. The run starts once it has enough. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `waits_for_disk` | `number` | The bytes `[run] min_free_disk` asks for. |
| `free` | `number` | The bytes that were free. |

### `ns unit run: rerun`

Printed when `ship` finds checks on the change request failed and the forge starts running them again, once, before `ship` decides, and again when the rerun has ended. When the forge refuses the rerun or can run none of the failed checks again, only the line with `result` is printed. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | Always `ship`. |
| `rerun` | `array` | The names of the checks that failed and are run again. |
| `result` | `string` | Only once the rerun has ended: `passed`, `failed` (a check failed for the code, and the unit goes back to `build`), `checks_infra` (every failed check was cancelled, timed out or never started, and `ship` runs again), `unfinished` when the rerun did not finish in time or its checks could not be read, or `not_rerun` when the forge refused the rerun or could run none of the failed checks again, and the first failure stands. |

### `ns unit run: rebase`

Printed before `build`, `verify` or `review` runs when the unit's base branch has moved since its base was recorded, or its workspace holds a rebase a session left unfinished, unless `[run] rebase_on_resume` is `false`: when a unit is resumed in one of them, and before each `verify` and `review` of a run. It says why the unit's base moved before `ship`, or why it did not. A `conflict`, or checks that fail on the rebased head, are followed by the move to `build`. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state about to run. |
| `rebase` | `string` | `clean` (the branch sits on the new base), `conflict` (`build` is to resolve the conflict: the branch is as it was, or, with work that was not committed or a rebase left unfinished, the rebase is unfinished in the workspace) or `skipped` (nothing was changed, and the new base is left to `ship`). |
| `onto` | `string` | The base branch's newest commit, or, for a rebase left unfinished that conflicts, the commit it is onto. It is now the unit's recorded base, unless `skipped`. |
| `base` | `string` | The unit's recorded base before. |
| `why` | `string` | Only with `skipped`: `uncommitted` (the workspace holds work not committed in the middle of a merge, a cherry-pick or a revert). |

### `ns unit run: base_refused`

Printed when the unit's recorded base is not a commit of the base branch as the remote has it, or there is no base branch to check it against, because the remote has none or the main checkout is on no branch: before `verify`, `review` or `ship` judges the change, before `build` when the unit is resumed there, and after a `build` that resolved a rebase conflict or fixed what a review found. The change is judged from where the branch leaves the base branch instead, when there is one, and `ship` leaves the unit for a person to merge ([`STATES.md`](STATES.md) has the rules). Printed once for each commit refused. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state about to run, or `build` after one that resolved a conflict or fixed what a review found. |
| `base_refused` | `string` | The recorded base that was refused. |
| `why` | `string` | What it means, in a sentence. |

### `ns unit run: base_rechecked`

Printed when a check of a recorded base refused earlier (`base_refused`, above) comes out other than the last one did: it passes, because the commit has reached the base branch since, or it is refused again. It decides whether `ns unit show` and `ns unit list --attention` still give the refusal as a reason a person must merge. It does not change what `ship` holds the unit for, or which approval counts. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state about to run, or `build` after one that resolved a conflict or fixed what a review found. |
| `base_rechecked` | `string` | The recorded base that was checked again. |
| `passed` | `boolean` | Whether it is a commit of the base branch now. |
| `why` | `string` | Only when `passed` is `false`: what it means, in a sentence. |

### `ns unit run: stopped`

Printed when the harness has reached its usage limit or does not start sessions as `ns` asks, when `ns unit stop` stopped the unit, or when `ns runner stop --now`, an interrupt or a request to terminate stopped the `ns runner start` running it, or when a supervised night ended with its offer unclaimed. With a usage limit, an unfit harness, the runner's stop or an unclaimed offer the unit is left as it was, with its status as before; stopped by request it is labeled `status:waiting-for-human`. Either way nothing is logged for the state it was in, so the unit resumes there: with `usage_limit`, `harness_unfit` or `by_request`, `ns unit run <unit>` resumes it and the exit status is not zero; with `until`, the next `ns runner start` offers it again and the exit status is not zero; with `runner_stop`, the next `ns runner start` resumes it and the exit status is that of `ns runner start: stopped`. Also written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `stopped` | `string` | `usage_limit`, `harness_unfit` when the harness started a session in another way than `ns` asked and `ns` ended it there, `by_request` when `ns unit stop` stopped it, `runner_stop` when the runner's stop did, or `until` when, under `--supervised` in `ns runner start`, no one claimed its offer before the time `--until` gives. |
| `reason` | `string` | Only with `usage_limit`, the limit, in a sentence, with when it resets when the harness says, and with `harness_unfit`, what is wrong and what to do. |
| `offer` | `string` | Only with `until`: the offer no one claimed, which is removed; the unit is left as it was and `ns runner start` offers it again the next night. |
| `state` | `string` | Only with `by_request` and `runner_stop`: the state the unit was stopped in, where it resumes. |

## `ns runner start`

`ns runner start` prints the events of each unit it runs, as `ns unit run` does, and the events below. Before anything else it prints a `signal` event, as `ns signal run` does, for each signal the repository names, and then a `scan` event, as `ns scan run` does, on a night the repository asks for one.

### `ns runner start: plan`

Printed by `ns runner start --dry-run` instead of running anything: what a night would do. Each list holds objects with `unit` (a number) and `title`; `skipped` holds `unit` and `why`, and names a ready unit that waits for an area with the unit that has taken it, and one that waits for an approval with what to do.

| Field | Type | Meaning |
|---|---|---|
| `queue` | `array` | The units that would be run, in order. |
| `triage` | `array` | The units that would be triaged first. |
| `repro` | `array` | The units that would be given a reproduction first. |
| `skipped` | `array` | The units left out, each with `why`. |
| `filter` | `object` | What `--milestone`, `--type` and `--label` narrow the night to: `milestone`, a string or null, and `types` and `labels`, lists of strings, empty when the flag is not given. |

### `ns runner start: waits_for_place`

Printed when a night could start a unit and units it did not start, such as one from `ns unit run`, have or wait for a place of `[run] max_running`, and again when they change. The night starts a unit when a place is free that no `ns unit run` waits for. It is not printed while only the night's own units have the places.

| Field | Type | Meaning |
|---|---|---|
| `waits_for_place` | `array` | The numbers of the units that run now, which have every place there is, or all but those kept for `ahead`. |
| `ahead` | `array` | The numbers of the units that began to wait earlier and start first, first to start first. |

### `ns runner start: waits_for_disk`

Printed when a night could start a unit and the filesystem that holds the workspaces has less free space than `[run] min_free_disk`. The night starts a unit once it has enough.

| Field | Type | Meaning |
|---|---|---|
| `waits_for_disk` | `number` | The bytes `[run] min_free_disk` asks for. |
| `free` | `number` | The bytes that were free. |

### `ns runner start: stopped`

Printed when the night ends before the units run out. `usage_limit` and `until` end it with a zero exit status; `went_wrong` and `harness_unfit` with a non-zero one; `runner_stop` with a zero one unless a unit of the night did not finish.

| Field | Type | Meaning |
|---|---|---|
| `stopped` | `string` | Why: `usage_limit` when the harness's limit resets after the time `--until` gives or is not known, `harness_unfit` when the harness does not start sessions as `ns` asks, `went_wrong` when units in a row went wrong in the harness, `until` when the time given to `--until` has come, `runner_stop` when `ns runner stop`, an interrupt or a request to terminate stopped it. |
| `reason` | `string` | Only with `usage_limit`, `harness_unfit`, `went_wrong` and `runner_stop`: the cause, in a sentence. |
| `offer` | `string` | Only with `until` under `--supervised`: the offer no one claimed before the time `--until` gives, which is removed. The unit keeps its state for the next night. |
| `units` | `array` | Only with `went_wrong`: the numbers of the units that went wrong, in order. |

### `ns runner start: idle`

Printed under `--until` when no unit is ready: the night waits `--poll-seconds`, or until the time `--until` gives if that comes first, then triages the units filed since it last looked and looks again.

| Field | Type | Meaning |
|---|---|---|
| `idle` | `string` | When it looks again, in RFC 3339. |

### `ns runner start: unit`

Printed after each unit `ns runner start` ran, whether it finished or not.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `ok` | `boolean` | Whether the run ended without an error. |
| `status` | `array` | The unit's `status:` labels on the forge when it ended. |
| `change_request` | `string or null` | The URL of the unit's change request; `null` when it has none. |
| `tokens` | `object` | The night's running total after this unit: `input`, `output`, `cache_read` and `cache_write`, kept apart and never summed, over the sessions kept so far in the night, `known` and `unknown` (sessions whose tokens cannot be read, left out of the totals). With no known session the four totals are absent. |
| `error` | `string or null` | What went wrong; `null` when `ok`. |

## `ns runner stop`

`ns runner stop` prints one line once it has asked the `ns runner start` of the repository to end its night, and nothing when none runs. What that process prints then is under `ns runner start: stopped`, and with `--now` also `ns unit run: stopped` with `runner_stop`.

### `ns runner stop: stop`

| Field | Type | Meaning |
|---|---|---|
| `pid` | `number` | The `ns runner start` asked to stop. |
| `stop` | `string` | `after_unit` when every unit it runs finishes first, `now` with `--now`. |
| `units` | `array` | Only with `--now`: the numbers of the units stopped that the runner did not run. |

## `ns unit grade`

`ns unit grade <unit>` prints the events of `ns unit run` its retrospective prints (`merged`, `session` and `heartbeat`), then the line below. It prints nothing more on stdout when it fails. When `ns unit stop` stops it, it prints `ns unit run: stopped` with `by_request` and the state `retrospective` instead of the line below, logs it, leaves the labels as they are and exits non-zero; `ns unit grade <unit>` grades the unit again.

### `ns unit grade: retrospective`

The last line: what became of grading the unit.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `retrospective` | `string` | `graded` when grades of the unit were kept, `skipped` when the retrospective ran and kept none (it is disabled, or its session failed, timed out or gave no valid grade line; the run log says why), `already_graded` when the unit had grades and nothing ran. |

## `ns unit stop`

`ns unit stop <unit>` prints one line once it has asked the process that runs the unit to stop it, and nothing when no process runs it. What that process prints then is under `ns unit run: stopped`. It also removes the unit's offer of a supervised run, claimed or not, so a later `ns session start` or `ns session end` of it is turned down. When it is `ns unit grade` or `ns workspace prune`, the state is `retrospective`, the labels are left as they are, the workspace and branch are kept, and `ns unit grade <unit>` grades the unit again.

### `ns unit stop: stop`

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | The unit's number. |
| `pid` | `number` | The process asked to stop: the `ns unit run`, `ns runner start`, `ns unit grade` or `ns workspace prune` that runs the unit. |

## `ns unit wait`

`ns unit wait` prints one line, the first move that matches `--unit` and `--on`, then exits 0. Of the offers a batch logged at once it prints one for each call, in order: a call started again also reports an offer still open that an earlier call did not print. It prints nothing when `--timeout` passes first. A reader tells the three events apart by `move`: `night_ended`, `offer`, or else a unit's move. `offer` is the run's `offer` event with `move` added; each other is the run log's `attention` entry with `attention` renamed `move`. `unit` is a number on each.

### `ns unit wait: unit`

A unit moved: `stuck`, `waiting_for_human`, `merged`, `stopped`, `not_merged` or `waits_for_unit`. Its fields are the facts a `[notify]` command gets. `stopped` is a run that ended without moving the unit, for a usage limit, an unfit harness, `ns unit stop` or the runner's stop; the unit sits in its state with no run, and `ns unit run` resumes it there. `not_merged` is `ship` leaving the change request to a person because the change touches a path that has an owner in `CODEOWNERS`, the risk classifier held it or the unit's recorded base was refused, with the reason `ship` gave; it comes just before `waiting_for_human` for the same unit, which a supervisor that listens for both reads second. A merge that the base branch kept moving from leaves the unit `stuck` with `base_moved` and has no `not_merged` move. `waits_for_unit` is a unit that waits in `ship` for another that merges next; it goes on by itself, and no `[notify]` command is run for it.

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | `stuck`, `waiting_for_human`, `merged`, `stopped`, `not_merged` or `waits_for_unit`. |
| `unit` | `number` | The unit's number. |
| `title` | `string` | The unit's title; empty when the forge could not say. |
| `state` | `string` | The state the unit is in: `stuck`, the state it waits before, `done`, `ship` for `waits_for_unit`, or for `stopped` the state it was stopped in, where it resumes. |
| `reason` | `string` | Why: the reason of the move to `stuck`, `gate`, `merge`, for `stopped` the `stopped` value of `ns unit run: stopped` (`usage_limit`, `harness_unfit`, `by_request`, `runner_stop` or `until`), for `not_merged` the sentence of `ns unit run: not_merged`, for `waits_for_unit` a sentence that names the unit it waits for, or empty. |
| `url` | `string` | The address of the unit's change request, or of the unit before it has one; empty when the forge could not say. |
| `at` | `number` | When the move was logged, in seconds since the epoch. |

### `ns unit wait: night_ended`

A night of `ns runner start` ended.

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | Always `night_ended`. |
| `summary` | `string` | The path of the night's summary. |
| `at` | `number` | When the night ended, in seconds since the epoch. |

### `ns unit wait: offer`

A supervised run offered a session. No `[notify]` command is run for it.

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | Always `offer`. |
| `unit` | `number` | The unit's number. |
| `offer` | `string` | The offer's id, which `ns session start` takes. |
| `state` | `string` | The state the session runs for. |
| `at` | `number` | When the offer was logged, in seconds since the epoch. |

## `ns session list` and `ns session show`

`ns session list` prints one line for each offer of the repository that a supervisor can still claim or end, claimed or not, ordered by id, then exits 0. `ns session show <id>` prints the one line of that offer, and exits 1 with nothing printed when there is none. Neither changes anything.

### `ns session list: offer`

| Field | Type | Meaning |
|---|---|---|
| `offer` | `string` | The offer's id, `<unit>-<state>-<n>`. |
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state the session runs for. |
| `workspace` | `string` | The path of the workspace the session works in. |
| `write` | `boolean` | Whether the session may change files. |
| `model` | `string or null` | The model `ns` would choose for it; `null` is the harness's own. |
| `effort` | `string or null` | The effort `ns` would choose for it; `null` is the harness's own. |
| `claimed` | `boolean` | Whether `ns session start` has claimed it. |

### `ns session show: offer`

The fields of `ns session list: offer`.

| Field | Type | Meaning |
|---|---|---|
| `offer` | `string` | The offer's id. |
| `unit` | `number` | The unit's number. |
| `state` | `string` | The state the session runs for. |
| `workspace` | `string` | The path of the workspace the session works in. |
| `write` | `boolean` | Whether the session may change files. |
| `model` | `string or null` | The model `ns` would choose for it; `null` is the harness's own. |
| `effort` | `string or null` | The effort `ns` would choose for it; `null` is the harness's own. |
| `claimed` | `boolean` | Whether `ns session start` has claimed it. |

## `ns signal run`

### `ns signal run: signal`

Printed for each signal once it is known what came of it. Not written to the run log.

| Field | Type | Meaning |
|---|---|---|
| `signal` | `string` | The signal's name, its key in `[signals]`. |
| `result` | `string` | `healthy`; `crossed`, only with `--dry-run`, which goes no further; `filed` when it crossed and `ns` filed a unit; `open` when it crossed and an open unit has it; `dismissed` when it crossed with a finding whose unit was closed as not planned, by a person or by `ns unit triage`; `not_filed` when it crossed and no unit could be filed; `could_not_run` when the command said nothing about health. |
| `unit` | `number` | Only with `filed`, `open` and `dismissed`: that unit. |
| `reason` | `string` | Only with `not_filed` and `could_not_run`: why, in a sentence. |

## `ns scan run`

`ns scan list` prints the event of each scan so far, oldest first, and then those of its own.

### `ns scan run: scan`

Printed once a scan has ended. Not written to the run log, but kept in `scans.jsonl` in the `ns` state directory, except with `--dry-run`.

| Field | Type | Meaning |
|---|---|---|
| `scan` | `string` | `scanned`; `failed` when it went wrong or no answer could be read; `stopped` when it ended early because the runner was stopped; `planned`, only with `--dry-run`, which has none of the fields from `filed` on. |
| `date` | `string` | The date whose part it read, like `2026-03-10`: of a night, the date it started on. |
| `part` | `number` | Which part of the code it read, from 1. |
| `parts` | `number` | How many parts there are. |
| `files` | `array` | The paths of the part's files. |
| `filed` | `array` | The units it filed, the worst finding first. |
| `withheld` | `array` | The files of the findings it did not file, since each may be a security fault and the repository is not known to be private. |
| `known` | `array` | For each finding that was filed or dismissed already, the unit that has it. |
| `known_withheld` | `array` | For each finding that an earlier scan withheld, its file. |
| `rejected` | `number` | How many findings the second session did not confirm. |
| `left_out` | `number` | How many findings were none of these: past the most a scan files or checks, of a file in another part, with no clear answer from the second session, or not to be read. |
| `findings` | `array` | Only from `ns scan list`: an object for each finding, with its `result`, which is `filed`, `withheld`, `known`, `rejected` or `left_out`; the `unit` or the `withheld` file that has it; its `title`, empty when it could not be read and left out for a withheld one; for one that was taken for a withheld finding, its own `place`, such as `src/app.rs:200`, or `null` when none can be read; and the `reason` it was rejected or left out. |
| `tokens` | `object` | What it cost: how many sessions have their tokens `known` and `unknown`, and the `input`, `output`, `cache_read` and `cache_write` of the known ones, left out when there are none. |
| `reason` | `string` | Only with `failed`: why, in a sentence. |
| `at` | `number` | Only from `ns scan list`: when it was kept, in seconds since the epoch. |

## `ns scan list`

### `ns scan list: withheld`

One for each withheld finding whose file is still there.

| Field | Type | Meaning |
|---|---|---|
| `withheld` | `string` | The path of the file. |
| `place` | `string or null` | The lines the finding is about, such as `src/app.rs:12-14`; `null` when its text names none that can be read. |

## `ns event list`

`ns event list` prints the events of the repository's run log, oldest first, one line each, from the main checkout or any workspace, then exits 0. Each line is the event as it was written to the run log, with `unit` a number and `at`, when it was written, in seconds since the epoch. The events of `ns unit run` (and so of the units `ns runner start` runs) that say "Also written to the run log" are there with the fields they were printed with, except the `not_merged` of a base branch that kept moving, which is not written. The entries listed above as not printed are printed too, and a reader skips what it does not know.

`--since <duration>` (`30s`, `30m`, `6h`, `2d`; `24h` by default) keeps the events written within that long before now, and `--unit <n>` keeps that unit's. `--follow` goes on printing each event as it is written, whatever wrote it, and waits for a log that does not exist yet; it exits 0 on an interrupt or a request to terminate. It never writes the log. This is the run log's interface: its file is not.

## `ns unit log --json`

`ns unit log <unit> --json` prints each message of the unit's harness sessions, oldest session first, as one line, instead of the rendered text. `--state` and `--last` pick the same sessions as without `--json`. A message is what the agent said, a tool it called or what the tool returned.

### `ns unit log --json: message`

| Field | Type | Meaning |
|---|---|---|
| `state` | `string` | The state the session ran for. |
| `n` | `number` | Which session of that state, from 1. |
| `kind` | `string` | `text` for what the agent said, `tool_call` for a tool it called, `tool_result` for what the tool returned, or `missing`, the one line of a session whose transcript was not kept, such as one a supervisor ran. |
| `text` | `string` | Only on `text` and `tool_result`: the whole text. |
| `tool` | `string` | Only on `tool_call`: the name of the tool. |
| `input` | `object` | Only on `tool_call`: the tool's input as the harness gave it. |
