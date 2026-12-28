# Labels

What the repository's labels mean. Read by `ns-triage` and `ns-sdlc-intent`.

- **`area:`**: what a unit is about. A unit gets every area it is about and no more, because `ns` keeps two units that share an `area:` label from running at once.
  - `area:runner`: `ns runner`, the night loop, its summary and filters.
  - `area:states`: the state machine and `build`, `review` and `retrospective`.
  - `area:ship`: `ship`, the merge, the merge queue, reservations, rebase and approvals.
  - `area:forge`: the forge client, labels, triage and sync.
  - `area:workspace`: workspaces, branches, the version control and `clean_up`.
  - `area:harness`: harnesses, sessions, supervised offers, transcripts and tokens.
  - `area:observe`: `ns unit list`, `show`, `log` and `wait`, events, status and the run log.
  - `area:config`: `nightshift.toml`, settings, `ns init`, `ns doctor`, upgrade and notify.
  - `area:skills`: the `ns-*` skills.
  - `area:evals`: the skill evals.
  - `area:repo`: repo-wide docs, conventions and config.
- **`type:`**: the kind of change, named as the Conventional Commit types are (`type:feat`, `type:fix`, `type:refactor`, `type:docs`, `type:test`, `type:chore` and so on). It becomes the type in the change request's title.
- **`priority:`**: `priority:critical` is fix next, `priority:high` blocks other work or breaks the factory or is a security issue, `priority:medium` is normal, `priority:low` can wait.
- **`status:`**: where the unit is. `docs/STATES.md` has what each means. `ns` owns it while a unit runs, so do not set it by hand on a unit in progress.
- **`needs-human-merge`**: on a change request `ns` left for a person to merge.
- **`accepted-with-findings`**: on a change request a person let ship with `ns unit run <unit> --decide accept`, though its last review left findings open.
- **`breaking change`**: the change alters behavior users or skills depend on.
- **`autorelease:`**: release-please's own labels; leave them alone.
