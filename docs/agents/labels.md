# Labels

What the repository's labels mean. Read by `ns-triage` and `ns-sdlc-intent`.

- **`area:`**: what a unit is about. A unit gets every area it is about and no more, because `ns` keeps two units that share an `area:` label from running at once (`[run] one_unit_per_area`). The `ns` Rust CLI is split into:
  - `area:runner`: `ns runner`, the night loop, its summary and filters.
  - `area:states`: the state machine and `build`, `verify`, `review` and `retrospective`.
  - `area:ship`: `ship`, the merge, the merge queue, reservations, rebase and approvals.
  - `area:forge`: the forge client, labels, triage and sync.
  - `area:workspace`: workspaces, branches, the version control and `clean_up`.
  - `area:harness`: harnesses, sessions, supervised offers, transcripts and tokens.
  - `area:observe`: `ns unit list`, `show`, `log` and `wait`, events, status and the run log.
  - `area:config`: `nightshift.toml`, settings, `ns init`, `ns doctor`, upgrade and notify.

  Outside the CLI, `area:skills` is the `ns-*` skills, `area:evals` the skill evals, and `area:repo` repo-wide docs, conventions and config.
- **`type:`**: the kind of change, named as the Conventional Commit types are (`type:feat`, `type:fix`, `type:refactor`, `type:docs`, `type:test`, `type:chore` and so on). It becomes the type in the change request's title.
- **`priority:`**: `priority:critical` is fix next, `priority:high` blocks other work or breaks the factory or is a security issue, `priority:medium` is normal, `priority:low` can wait.
- **`status:`**: where the unit is. `ns` owns it while a unit runs, so do not set it by hand on a unit in progress.
  - `status:needs-triage`: new, not yet triaged.
  - `status:needs-info`: waiting on the reporter.
  - `status:needs-repro`: a bug with no reliable failure yet; goes to `ns-troubleshoot`.
  - `status:needs-define`: the description does not say what passes or fails, or the change is large; goes to `ns unit define`. Also a unit whose spec is not planned yet.
  - `status:ready-for-agent`: has a spec, or an intent that already says what passes or fails; `ns runner start` takes it, unless its spec or its plan waits for a person to approve it (`ns unit list --attention` says so).
  - `status:wait`: ready for an agent, but held back for now. `ns unit hold <unit>` sets it on a ready unit, and `ns` leaves the unit alone until `ns unit release <unit>` makes it `status:ready-for-agent` again.
  - `status:in-progress`: `ns unit run` is working on it.
  - `status:waiting-for-human`: a person has to act and the unit is not stuck: a change request waiting for a merge, a spec or a plan that changed while the unit ran, or work that needs hardware, credentials or a decision.
  - `status:stuck`: a state failed every attempt, the verification could not prove the change, or the review still failed after its last round; a person looks first and resumes it with `ns unit run <unit>`.
  - `status:split`: split into child units; close it when they are done. `ns unit new --parent <unit>` sets it on that unit.
  - `status:wontfix`: closed as not planned.
- **`needs-human-merge`**: on a change request `ns` left for a person to merge, because it touches a path that has an owner in `CODEOWNERS` or that `[merge] two_approvals` names, or the risk classifier held it.
- **`accepted-with-findings`**: on a change request a person let ship with `ns unit run <unit> --decide accept`, though its last review left findings open.
- **`breaking change`**: the change alters behavior users or skills depend on.
- **`autorelease:`**: release-please's own labels; leave them alone.
