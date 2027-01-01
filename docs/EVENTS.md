# Events

The JSON that `ns` prints on stdout, for a program or a session that reads it. [STATES.md](STATES.md) says what the states, the waits and the reasons mean, and `ns <noun> <verb> --help` has the flags and the exit status. The one-line output of `ns unit new`, `hold` and `release` and of `ns workspace prune` is in their `--help`.

## The contract

- Each line is one JSON object, except under `ns unit list`. Lines of units that run at once are interleaved, each whole and with its `unit`.
- A field is added and never renamed or removed. Ignore fields and events you do not know. A break is deliberate, and the title or body of its commit names the event and the field.
- Events carry no version: that of `ns` is the version of the contract.
- A field that is not on every such line has a row that says when it is there.
- `unit` is always a number. A time is in seconds since the epoch, unless its row says otherwise.
- What `ns` writes to stderr is no contract, and nor are its files: read the run log with `ns event list`.

A test, `cli/tests/cli/events.rs`, compares the tables below with what `ns` prints.

## `ns unit run`

One line for each thing it does, as it does it, and each is also in the run log unless its section says otherwise. Tell the events apart by the first of these keys a line has: `blocked_by`, `waits_for_approval`, `waits_for_areas`, `took_over`, `merged`, `after_merge`, `comments_since_stuck`, `decided`, `waiting`, `unreviewed`, `not_merged`, `waits_for`, `waits_for_place`, `waits_for_disk`, `rerun`, `rebase`, `base_refused`, `base_rechecked`, `stopped`, `offer`, `session`, `heartbeat`, `from`, or else `state`.

### `ns unit run: state`

The run begins or resumes at a state, or has reached `done`.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | `setup`, `build`, `review`, `ship`, `retrospective`, `clean_up` or `done`. |

### `ns unit run: move`

The unit goes from one state to another.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `from` | `string` | A state, or `stuck`. |
| `to` | `string` | A state, or `stuck`. |
| `to_attempt` | `number` | Which attempt of `to` this will be, from 1. Not when a refresh sends a unit that waits for its merge back. |
| `attempt` | `number` | Which attempt of `from` ended. Only when `to` is not the next state. |
| `reason` | `string` | Why `to` is not the next state, and only then. To `stuck`: `failed`, `went_wrong`, `inconclusive`, `max_rounds`, `base_moved`, `unreviewed` or `checks_infra`. Back, to try again: one of these but `max_rounds` and `base_moved`, or `conflict`, a rebase conflict, which spends no attempt. Ahead: `unchanged`, from `build` to `ship`, since the code is what the last review passed; `waiting_for_human`, from `ship` to `clean_up`, since a person merges, which is no failure. A sentence when a stuck unit goes back to `build` because nothing changed since. |
| `error` | `string` | What went wrong, as on stderr. Only with `went_wrong`, and not always. It can hold the output of a hook: text nobody vetted. |
| `model` | `string or null` | The model of the session of `from`; `null` is the harness's own. Only out of `build` and `review`. |
| `effort` | `string or null` | As `model`, for the effort `ns` chose. |
| `artifact` | `string` | The path of `build.md` or `review-<n>.md`. Only out of `build` and `review`. |
| `verdict` | `string` | `PASS`, `FAIL` or `INCONCLUSIVE`: the whole review. Only out of `review`, as are the next five. Left out when a review ended in none of them. |
| `requirements` | `string` | The same three, on the requirements alone. |
| `findings` | `number` | The findings that stand. |
| `not_confirmed` | `number` | Those its verifiers did not confirm. |
| `sessions` | `array` | `{"name":..,"verdict":..}` for each review session. `verdict` is left out as above. |
| `outstanding` | `array` | The ids, such as `R2`, of the requirements left until after the merge, when there are any. |
| `change_request` | `string` | The address of the change request a person merges. Only with `waiting_for_human`. |
| `conflicts` | `array` | `{"file":..,"commit":..}` for each file that conflicted, with the newest commit on the base branch that changed it, left out when none did by that name. Only after a conflict. |
| `evidence` | `string` | Why a refresh failed. Only from `clean_up` to `build`. |

### `ns unit run: waiting`

The run stops at a gate, or for a person to merge. The next `ns unit run` goes on from there.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `waiting` | `string` | The state that runs next, or `merge`. |
| `change_request` | `string` | Its address. Only with `merge`. |
| `refresh` | `string` | Only with `merge`, from an `ns unit run` of a unit that waited already: `current`, already up to date with the base branch; `refreshed`, rebased, and the checks passed; `rechecked`, up to date, and its failed checks passed when run again. |
| `approvals` | `string` | Only with `merge`: as on `not_merged`. |
| `verdict` | `string` | This and those below repeat the move just before, when it had them. |
| `requirements` | `string` | |
| `findings` | `number` | |
| `not_confirmed` | `number` | |
| `artifact` | `string` | |
| `sessions` | `array` | |
| `outstanding` | `array` | |

### `ns unit run: stopped`

The run ends and the unit is still in its state, where it resumes. No attempt is spent.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `stopped` | `string` | `usage_limit`; `harness_unfit`, when the harness starts sessions in another way than `ns` asks; `by_request`, by `ns unit stop`, which labels the unit `status:waiting-for-human`; `runner_stop`, by the end of its night; `until`, when nobody claimed its offer before `--until`. All but `by_request` leave the unit its status label. |
| `reason` | `string` | A sentence. Only with `usage_limit` and `harness_unfit`. |
| `offer` | `string` | The offer nobody claimed, now removed. Only with `until`. |
| `state` | `string` | Only with `by_request` and `runner_stop`. |

### `ns unit run: session start`

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `session` | `string` | `start` |
| `state` | `string` | The state it runs for. |
| `n` | `number` | Its number among the sessions of that state, from 1. One started again after a usage limit has the same. |
| `model` | `string or null` | `null` is the harness's own. |
| `effort` | `string or null` | `null` is the harness's own. In a supervised run, what `ns` would choose and not what the session ran at. |

### `ns unit run: heartbeat`

While a session runs, every `--heartbeat-seconds`. None for an offer.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `heartbeat` | `string` | The state the session runs for. |
| `seconds` | `number` | How long it has run. |
| `last_tool` | `string or null` | The last tool it used; `null` before the first. |

### `ns unit run: session end`

However it ended.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `session` | `string` | `end` |
| `state` | `string` | |
| `n` | `number` | |
| `seconds` | `number` | |
| `model` | `string or null` | The model its transcript records; `null` when it records none. |
| `tokens` | `object` | `input`, `output`, `cache_read` and `cache_write`, each `null` when not known. Never summed. |

### `ns unit run: offer`

Under `--supervised`, a session that waits for a supervisor to claim it with `ns session start`. Sessions that may run side by side are offered together. The same offer is printed again after a usage limit.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `offer` | `string` | Its id, `<unit>-<state>-<n>`. |
| `state` | `string` | |

### `ns unit run: blocked_by`

Nothing runs, and the exit status is not zero.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `blocked_by` | `array` | The open units that block it. |

### `ns unit run: waits_for_approval`

Nothing runs, and the exit status is not zero; or a run stops before its next session, because the spec or the plan changed. `ns runner start` prints it for each ready unit it passes over, and does not log it.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `waits_for_approval` | `string` | Why, in a sentence. From `ns runner start` it ends with what to do. |
| `next` | `string` | What a person does. Not from `ns runner start`. |

### `ns unit run: waits_for_areas`

As `blocked_by`, for the areas other units have taken. `ns runner start` prints it for each ready unit it passes over, and does not log it.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `waits_for_areas` | `array` | `{"unit":..,"area":..}` for each area: the unit that has taken it, and its label. |

### `ns unit run: waits_for_place`

The run waits, and starts by itself. Printed again when what it waits for changes. A night prints it without `unit`, about units it did not start, and does not log it.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | Not from `ns runner start`. |
| `waits_for_place` | `array` | The units that run now. |
| `ahead` | `array` | Those that began to wait earlier, the first to start first. |

### `ns unit run: waits_for_disk`

As `waits_for_place`, for free disk space.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | Not from `ns runner start`. |
| `waits_for_disk` | `number` | The bytes `[run] min_free_disk` asks for. |
| `free` | `number` | The bytes that are free. |

### `ns unit run: waits_for`

The unit waits in `ship` for one that merges first, and goes on by itself.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | `ship` |
| `waits_for` | `number or null` | That unit; `null` once the wait is over. |

### `ns unit run: rebase`

The base branch had moved before `build` or `review`, or a session left a rebase unfinished.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | The state about to run. |
| `rebase` | `string` | `clean`; `conflict`, which `build` is to resolve; `skipped`, nothing changed, and `ship` rebases later. |
| `onto` | `string` | The commit it is rebased onto. |
| `base` | `string` | The recorded base before. |
| `why` | `string` | `uncommitted`: work that is not committed, in the middle of a merge. Only with `skipped`. |

### `ns unit run: base_refused`

The unit's recorded base is not on the base branch, or there is no base branch to check it against. A person merges the change.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | |
| `base_refused` | `string` | The commit refused. |
| `why` | `string` | A sentence. |

### `ns unit run: base_rechecked`

A base refused earlier now passes, or is refused again. It says whether `ns unit show` still gives the refusal as a reason, and does not change which approval counts.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | |
| `base_rechecked` | `string` | The commit. |
| `passed` | `boolean` | Whether it is on the base branch now. |
| `why` | `string` | A sentence. Only when it did not pass. |

### `ns unit run: unreviewed`

`ship` found the branch at a commit that no review passed. It pushes nothing, and a move follows.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | `ship` |
| `unreviewed` | `string` | The commit the branch is at. |
| `reviewed` | `string` | The commit the last review passed, or `ns` took over from a person. Left out when there is none. |
| `why` | `string` | A sentence. |

### `ns unit run: rerun`

The forge runs failed checks of the change request again, once. A second line has the `result`; when the forge refuses, it is the only one.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | `ship` |
| `rerun` | `array` | The names of the checks. |
| `result` | `string` | `passed`; `failed`, for the code; `checks_infra`, CI itself failed them; `unfinished`; or `not_rerun`, the forge would not run them, and the failure stands. Only once it is known. |

### `ns unit run: not_merged`

`ship` leaves the merge to a person. Also when the base branch kept moving, and then it is not in the run log and the unit is stuck.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `state` | `string` | `ship` |
| `not_merged` | `string` | Why, in a sentence. |
| `approvals` | `string` | What is missing of the approvals `[merge] two_approvals` asks for, when any is. |
| `guarded` | `string` | Why no approval given beforehand lets `ns` merge, when none does, also beside another reason in `not_merged`: the deploy page guards the merge or cannot be read, or the change request merges into another branch than the base branch. |

### `ns unit run: merged`

A person merged the change request. The unit is graded next.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `merged` | `number` | The change request's number. |
| `merged_at` | `number` | When the forge says it. |

### `ns unit run: after_merge`

One for each requirement checked after the merge. `ns runner start` checks an `unchecked` one again on later nights.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `after_merge` | `string` | The requirement's id, such as `R2`. |
| `result` | `string` | `confirmed`, `failed` or `unchecked`. |
| `item` | `string` | Its `AFTER MERGE` line. |
| `reason` | `string` | What the check saw, or what would prove it. |
| `section` | `string` | The requirement's part of the proof. Only with `unchecked`. |
| `follow_up` | `number` | The unit filed for it. Only with `failed`, when one could be filed. |

### `ns unit run: took_over`

A stuck unit goes on with the change request a person opened for it.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `took_over` | `number` | The change request's number. |
| `commit` | `string` | Its last commit. `ship` takes it for one that passed. |
| `merged_at` | `number` | Only when it has merged. |

### `ns unit run: decided`

`ns unit run --decide` did what a person decided. This is also the move.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `decided` | `string` | `accept`, `build` or `close`. |
| `from` | `string` | `stuck`, or the state the unit stopped in. Not with `close`. |
| `to` | `string` | `ship` or `build`. Not with `close`. |
| `note` | `string` | The `--note`. Only with `build`. |

### `ns unit run: comments_since_stuck`

A unit stuck as `inconclusive` resumes, and `review` is shown what the team answered.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `comments_since_stuck` | `number` | The comments posted or edited since. |

## `ns runner start`

It prints a `signal` line for each signal of the repository, a `scan` line on a night it scans, the events of `ns unit run` for each unit it runs, and those below. A line with `route` is none of them: it is the result of a triage or a troubleshoot, as `ns unit triage` and `ns unit troubleshoot` print it. None of those below is in the run log.

### `ns runner start: plan`

The only line of `--dry-run`. The first three list `{"unit":..,"title":..}`, in the order they would go.

| Field | Type | Meaning |
|---|---|---|
| `queue` | `array` | The units to run. |
| `triage` | `array` | The units to triage first. |
| `repro` | `array` | The units to give a reproduction first. |
| `skipped` | `array` | `{"unit":..,"why":..}` for each unit left out. |
| `filter` | `object` | `milestone`, a string or null, and the lists `types` and `labels`: what the flags narrow the night to. |

### `ns runner start: unit`

A unit's run ended.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `ok` | `boolean` | Whether it ended without an error. |
| `error` | `string or null` | |
| `status` | `array` | The unit's `status:` labels now. |
| `change_request` | `string or null` | Its address. |
| `tokens` | `object` | The night's total so far: `input`, `output`, `cache_read` and `cache_write`, left out when none is known, and how many sessions are `known` and `unknown`. |

### `ns runner start: idle`

Under `--until`, no unit is ready.

| Field | Type | Meaning |
|---|---|---|
| `idle` | `string` | When it looks again, in RFC 3339. |

### `ns runner start: stopped`

The night ends before the units run out. One that ran out of them, or reached `--max-units`, prints no such line.

| Field | Type | Meaning |
|---|---|---|
| `stopped` | `string` | `usage_limit`, `until` or `runner_stop`, with exit status 0 (for `runner_stop`, only when every unit finished); `harness_unfit` or `went_wrong`, when units in a row did, with another. |
| `reason` | `string` | A sentence. Not with `until`. |
| `offer` | `string` | The offer nobody claimed in time. Only with `until`, under `--supervised`. |
| `units` | `array` | The units that went wrong. Only with `went_wrong`. |

## `ns runner stop`

### `ns runner stop: stop`

| Field | Type | Meaning |
|---|---|---|
| `pid` | `number or null` | The night asked to stop; `null` when `--now` stopped only units. |
| `stop` | `string` | `after_unit`, or `now` with `--now`. |
| `units` | `array` | The units stopped that the night did not run, those that waited to start too. Only with `--now`. |

## `ns unit list`

One object, `{"units":[..]}`, with every open unit in the order a night takes them.

### `ns unit list: unit`

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `title` | `string` | |
| `status` | `string or null` | Its `status:` label. |
| `state` | `string or null` | The state the last move led to; `null` when it never ran. |
| `moved_at` | `number or null` | When that was. |
| `change_request` | `object or null` | `url`, `state` (`open`, `merged` or `closed`) and, for an open one while the merge queue is on and the workspace is there, `base`: `current`, `behind` or `unknown`. |
| `approved` | `object or null` | The approval of its merge: `covers` (`unit` or `all`), `until` (RFC 3339, or null) and `note`. Only for an open change request. |
| `running` | `object or null` | `pid` and `since` of the process that runs it now. |
| `stale` | `boolean` | `true` on a unit in progress that nothing runs or waits to run: its run was killed. |
| `offer` | `object` | `id` and `claimed`, when a supervised run waits on an offer. |
| `waits_for_areas` | `array` | As in `ns unit run: waits_for_areas`, on a ready unit that waits for any. |
| `blocker_note` | `string` | On a unit whose description names a blocker in another place than its `Blocked by: #a, #b` first line. It counts all the same. |

## `ns unit list --attention --json`

One line for each unit that needs a person, and none when there is none.

### `ns unit list --attention --json: unit`

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `title` | `string` | |
| `action` | `string` | `merge`, `stuck`, `approve` (a spec, a plan or a cut, or what to do about a missing spec), `plan`, `stale` (its run was killed), `gate` or `decide`. |
| `what` | `string` | What to do, in a few words. |
| `where` | `string` | An address, or how to do it. |
| `checks` | `object` | As in `ns unit show`. Only with `merge`. |
| `stopped` | `object` | As in `ns unit show`. Only with `stuck`, when the run log says it. |
| `waiting` | `string` | The state that runs next. Only with `gate`. |

## `ns unit show`

### `ns unit show: unit`

The fields of `ns unit list` but for `blocker_note`, and more.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `title` | `string` | |
| `status` | `string or null` | |
| `state` | `string or null` | |
| `moved_at` | `number or null` | |
| `change_request` | `object or null` | Also `checks`, for an open one: `state` is `passing`, `pending` or `failing`, and then `failing` has the names. |
| `approved` | `object or null` | |
| `running` | `object or null` | |
| `stale` | `boolean` | |
| `offer` | `object` | |
| `waits_for_areas` | `array` | |
| `records` | `object` | `spec` and `plan`, each `null` or its `text`, its `fingerprint`, and `approved` and `cleared`: `by`, `at` (RFC 3339) and `words`, or `null`. |
| `waits_for_approval` | `string` | Why it waits for an approval, when it does. |
| `next` | `string` | What a person does about that. Without it, the command that goes on with a unit that is `stale`, or that was stopped and has a workspace changed since. |
| `attempt` | `number or null` | The attempt its state is in; `null` when it never ran or is done. |
| `max_attempts` | `number` | `[run] max_attempts`. |
| `conflict_returns` | `number` | How often a rebase conflict sent it back to `build`. |
| `waits_for` | `number` | The unit that merges first, while its run waits for that. |
| `stopped` | `object` | `reason`, as on the move, and `state`. `next`, the command that builds on it, when its workspace was changed since. Only on a stuck unit. |
| `unreviewed` | `object` | `commit` and `why`, from the event `unreviewed` until a review or a person settles it. |
| `needs` | `object` | `review`, each reason a person must merge the change request, or `unproven`, each Must left unproven. Not when `ns` does not know what the person must do. |
| `after_merge` | `array` | `{"id":..,"item":..,"reason":..}` for each requirement still unchecked after the merge. |
| `tokens` | `object` | Of the sessions that ended: as on `ns runner start: unit`, and `by_state`, the same for each state. |
| `artifacts` | `object` | The paths `build`, `proof` and `review`, each when it exists. Only while the workspace does. |
| `findings` | `object` | Counts from the last review: `proof`, the requirements not met, and `review`, the findings of each session. With `--findings` also `text`, what they say. |

## `ns unit approve`

One line for each approval it changes:

- a spec or a plan: `{"unit":..,"approved":"spec"|"plan","fingerprint":..,"by":<account>,"next":<what to run>}`
- a merge: `{"unit":..,"approved":"unit","note":..}` or `{"approved":"all","until":<RFC 3339>,"note":..}`, with `"other_changes":<repository>` and `beware`, a sentence on what that includes, when it covers those too. `guarded` is there when the deploy page keeps the merge for a person all the same, for `all` that of every unit, or cannot be read: a sentence, also on stderr, by the page of the main checkout. For a unit whose recorded base was refused, stderr also says what else merges with it
- a merge of a change request `ns` did not make: `{"change_request":..,"approved":"change_request","commit":..,"note":..}`, with `"repository":<owner/name>` when `--repository` or the message names one, and `"approved":"release"` with `--release`, where it also covers a merge that the deploy page guards
- with `--revoke`: `{"unit":..,"revoked":true}`, `{"change_request":..,"revoked":true}`, with `"repository":<as given>` when `--repository` is, or `{"revoked":"all"}`

## `ns unit grade`

It prints the `merged`, `after_merge`, `session` and `heartbeat` events of `ns unit run`, then the line below. When it is stopped it prints `ns unit run: stopped` with the state `retrospective` instead.

### `ns unit grade: retrospective`

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `retrospective` | `string` | `graded`, `already_graded`, or `skipped`: it is disabled or gave no grade. |

## `ns unit stop`

### `ns unit stop: stop`

Nothing is printed when no process runs the unit. That process prints `ns unit run: stopped`.

| Field | Type | Meaning |
|---|---|---|
| `unit` | `number` | |
| `pid` | `number` | The process asked to stop. |

## `ns unit wait`

It prints the first move that matches and exits. One of several offers made together is printed by each call, until none is left. `move` tells the three events apart.

### `ns unit wait: unit`

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | `stuck`, `waiting_for_human`, `merged`, `stopped`, `not_merged`, which comes just before `waiting_for_human`, or `waits_for_unit`, which ends by itself. |
| `unit` | `number` | |
| `title` | `string` | Empty when the forge could not say. |
| `state` | `string` | `stuck`, `done`, or the state the unit is in or waits before. |
| `reason` | `string` | For `stuck`, as on the move. For `waiting_for_human`, `gate`, `merge` or `approval`. For `stopped`, as on `ns unit run: stopped`. For `not_merged` and `waits_for_unit`, a sentence, and for `not_merged` also what its `guarded` says. It can be empty. |
| `url` | `string` | Of the change request, or of the unit before it has one. Empty when the forge could not say. |
| `at` | `number` | |

### `ns unit wait: night_ended`

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | `night_ended` |
| `summary` | `string` | The path of the night's summary. |
| `at` | `number` | |

### `ns unit wait: offer`

| Field | Type | Meaning |
|---|---|---|
| `move` | `string` | `offer` |
| `unit` | `number` | |
| `offer` | `string` | |
| `state` | `string` | |
| `at` | `number` | |

## `ns session list`

One line for each offer that can still be claimed or ended. `ns session show <id>` prints the same line for one.

### `ns session list: offer`

| Field | Type | Meaning |
|---|---|---|
| `offer` | `string` | Its id. |
| `unit` | `number` | |
| `state` | `string` | |
| `workspace` | `string` | The path the session works in. |
| `write` | `boolean` | Whether it may change files. |
| `model` | `string or null` | What `ns` would choose; `null` is the harness's own. |
| `effort` | `string or null` | As `model`. |
| `claimed` | `boolean` | |

## `ns signal run`

### `ns signal run: signal`

| Field | Type | Meaning |
|---|---|---|
| `signal` | `string` | Its key in `[signals]`. |
| `result` | `string` | `healthy`; `could_not_run`; or it crossed: `filed`; `open`, an open unit has it; `dismissed`, its unit was closed as not planned; `not_filed`, no unit could be filed; `crossed`, only with `--dry-run`. |
| `unit` | `number` | Only with `filed`, `open` and `dismissed`. |
| `reason` | `string` | Only with `not_filed` and `could_not_run`. |

## `ns scan run`

### `ns scan run: scan`

`ns scan list` prints this line for each scan so far, then its own.

| Field | Type | Meaning |
|---|---|---|
| `scan` | `string` | `scanned`, `failed`, `stopped`, or `planned` with `--dry-run`, which has none of the fields from `filed` on. |
| `date` | `string` | Like `2026-03-10`; of a night, the date it started on. |
| `part` | `number` | The part of the code it read, from 1. |
| `parts` | `number` | How many there are. |
| `files` | `array` | The paths of that part. |
| `filed` | `array` | The units it filed, the worst first. |
| `withheld` | `array` | The files of the findings it kept off the forge, since each may be a security fault. |
| `known` | `array` | For each finding filed or dismissed before, its unit. |
| `known_withheld` | `array` | For each finding withheld before, its file. |
| `rejected` | `number` | Findings the second session did not confirm. |
| `left_out` | `number` | Findings that were none of these, such as past the most a scan checks. |
| `findings` | `array` | Only from `ns scan list`, an object for each finding: `result` (`filed`, `withheld`, `known`, `rejected` or `left_out`), its `unit` or its `withheld` file, its `title` (not for a withheld one), the `reason` it was rejected or left out, and for one taken for an earlier withheld finding its `place` or null. |
| `tokens` | `object` | As on `ns runner start: unit`. |
| `reason` | `string` | Only with `failed`. |
| `at` | `number` | Only from `ns scan list`. |

## `ns scan list`

### `ns scan list: withheld`

One for each withheld finding whose file is still there.

| Field | Type | Meaning |
|---|---|---|
| `withheld` | `string` | The path of the file. |
| `place` | `string or null` | Such as `src/app.rs:12-14`; `null` when its text names none. |

## `ns unit log --json`

### `ns unit log --json: message`

Each message of the unit's sessions, the oldest first.

| Field | Type | Meaning |
|---|---|---|
| `state` | `string` | |
| `n` | `number` | |
| `kind` | `string` | `text`, what the agent said; `tool_call`; `tool_result`; or `missing`, the one line of a session whose transcript was not kept. |
| `text` | `string` | Only on `text` and `tool_result`. |
| `tool` | `string` | Only on `tool_call`: its name. |
| `input` | `object` | Only on `tool_call`. |

## `ns event list`

Each entry of the run log, the oldest first, with `at`, when it was written: the events of `ns unit run`, and these, which nothing else prints. Any other entry is internal to `ns` and may change or go.

| Key | What the entry says |
|---|---|
| `attention` | What `ns unit wait` prints as `move`, with the same fields. Also `merge_approved`, a merge that your approval let through: `change_request`, `approval` (`unit`, `all`, `change_request` or `release`) and `note`. For one `ns` did not make, `change_request` is its address, `commit` is there and `unit` is not. |
| `holds` | Every reason a person must merge the change request, a list, when `ship` left one open. |
| `risk` | The risk classifier's answer: `hold`, `pass` or `failed` (none), with `reason`, the `commit` it was asked about and the `base` of its diff. |
| `merged_as` | The commit on the base branch, with `change_request` and `merged_at`. Left out when the forge does not say it. |
